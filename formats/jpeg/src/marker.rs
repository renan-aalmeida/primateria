//! Marker and segment parsing, one scan at a time.
//!
//! Tables, the restart interval and the frame header persist across scans;
//! `Parser::next_scan` reads segments up to the next `SOS` (or `EOI`).

use primateria_core::{Error, Result};

use crate::huffman::DecodeTable;
use crate::quant::ZIGZAG;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Component {
    pub id: u8,
    pub h: u8,
    pub v: u8,
    pub quant_table: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct Frame {
    pub width: u16,
    pub height: u16,
    pub progressive: bool,
    pub components: Vec<Component>,
}

#[derive(Debug)]
pub(crate) struct ScanComponent {
    pub index: usize,
    pub dc_table: usize,
    pub ac_table: usize,
}

#[derive(Debug)]
pub(crate) struct Scan {
    pub components: Vec<ScanComponent>,
    pub spectral_start: u8,
    pub spectral_end: u8,
    pub ah: u8,
    pub al: u8,
}

#[derive(Debug)]
struct MarkerReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> MarkerReader<'a> {
    fn new(data: &'a [u8]) -> Result<Self> {
        if data.len() < 2 || data[0] != 0xFF || data[1] != 0xD8 {
            return Err(Error::Corrupt("jpeg: missing SOI"));
        }
        Ok(MarkerReader { data, pos: 2 })
    }

    /// Reads the next marker code, skipping `0xFF` fill bytes.
    fn next_marker(&mut self) -> Result<u8> {
        if self.data.get(self.pos).copied() != Some(0xFF) {
            if self.pos >= self.data.len() {
                return Err(Error::Corrupt("jpeg: truncated data"));
            }
            return Err(Error::Corrupt("jpeg: unexpected marker"));
        }
        while self.data.get(self.pos).copied() == Some(0xFF) {
            self.pos += 1;
        }
        let code = *self
            .data
            .get(self.pos)
            .ok_or(Error::Corrupt("jpeg: truncated data"))?;
        self.pos += 1;
        Ok(code)
    }

    /// Validates the segment length, slices the payload, and advances.
    fn read_segment(&mut self) -> Result<&'a [u8]> {
        let high = *self
            .data
            .get(self.pos)
            .ok_or(Error::Corrupt("jpeg: truncated data"))?;
        let low = *self
            .data
            .get(self.pos + 1)
            .ok_or(Error::Corrupt("jpeg: truncated data"))?;
        let length = usize::from(u16::from_be_bytes([high, low]));
        if length < 2 {
            return Err(Error::Corrupt("jpeg: invalid segment length"));
        }
        let start = self.pos + 2;
        let end = self
            .pos
            .checked_add(length)
            .ok_or(Error::Corrupt("jpeg: invalid segment length"))?;
        if end > self.data.len() {
            return Err(Error::Corrupt("jpeg: invalid segment length"));
        }
        self.pos = end;
        Ok(&self.data[start..end])
    }

    fn skip_segment(&mut self) -> Result<()> {
        self.read_segment().map(|_| ())
    }
}

/// Header state that persists across scans.
#[derive(Debug)]
pub(crate) struct Parser<'a> {
    reader: MarkerReader<'a>,
    pub frame: Option<Frame>,
    pub quant_tables: [Option<[u16; 64]>; 4],
    pub dc_tables: [Option<DecodeTable>; 4],
    pub ac_tables: [Option<DecodeTable>; 4],
    pub restart_interval: u16,
    /// Payload of the first `APP1` segment that starts `Exif\0\0`, without those 6 bytes.
    pub exif: Option<&'a [u8]>,
    /// Dots per inch from the first JFIF `APP0` that gives them.
    pub dpi: Option<(f32, f32)>,
    /// `APP2` `ICC_PROFILE` chunks as (sequence number, count, data).
    icc_chunks: Vec<(u8, u8, &'a [u8])>,
}

impl<'a> Parser<'a> {
    pub(crate) fn new(input: &'a [u8]) -> Result<Self> {
        Ok(Parser {
            reader: MarkerReader::new(input)?,
            frame: None,
            quant_tables: [None, None, None, None],
            dc_tables: std::array::from_fn(|_| None),
            ac_tables: std::array::from_fn(|_| None),
            restart_interval: 0,
            exif: None,
            dpi: None,
            icc_chunks: Vec::new(),
        })
    }

    /// The ICC profile from the `APP2` chunks: numbers 1..=count each once,
    /// all with the same count. Anything else reads as no profile and never
    /// fails the decode.
    pub(crate) fn icc_profile(&self) -> Option<Vec<u8>> {
        let count = self.icc_chunks.first()?.1;
        let mut chunks = self.icc_chunks.clone();
        chunks.sort_by_key(|&(number, _, _)| number);
        let in_order = chunks.len() == usize::from(count)
            && chunks
                .iter()
                .enumerate()
                .all(|(index, &(number, of, _))| usize::from(number) == index + 1 && of == count);
        let profile: Vec<u8> = chunks
            .iter()
            .flat_map(|&(_, _, data)| data)
            .copied()
            .collect();
        (in_order && !profile.is_empty()).then_some(profile)
    }

    /// Byte offset just past the last segment read; after `next_scan`
    /// returns a scan, this is where its entropy-coded data starts.
    pub(crate) fn position(&self) -> usize {
        self.reader.pos
    }

    /// Resumes marker parsing at `pos`, the end of a scan's entropy data.
    pub(crate) fn seek(&mut self, pos: usize) {
        self.reader.pos = pos;
    }

    /// Reads segments up to the next `SOS` and returns its validated scan,
    /// or `None` at `EOI`.
    pub(crate) fn next_scan(&mut self) -> Result<Option<Scan>> {
        loop {
            let marker = self.reader.next_marker()?;
            match marker {
                0xE0 => {
                    let payload = self.reader.read_segment()?;
                    self.dpi = self.dpi.or_else(|| jfif_dpi(payload));
                }
                0xE1 => {
                    let payload = self.reader.read_segment()?;
                    self.exif = self.exif.or(payload.strip_prefix(b"Exif\0\0"));
                }
                0xE2 => {
                    let payload = self.reader.read_segment()?;
                    if let Some(&[number, count, ref data @ ..]) =
                        payload.strip_prefix(b"ICC_PROFILE\0")
                    {
                        self.icc_chunks.push((number, count, data));
                    }
                }
                // Other APPn, COM, JPGn: skipped by length.
                0xE3..=0xFE => self.reader.skip_segment()?,
                // TEM carries no length.
                0x01 => {}
                0xDB => {
                    let payload = self.reader.read_segment()?;
                    parse_dqt(payload, &mut self.quant_tables)?;
                }
                0xC4 => {
                    let payload = self.reader.read_segment()?;
                    parse_dht(payload, &mut self.dc_tables, &mut self.ac_tables)?;
                }
                0xDD => {
                    let payload = self.reader.read_segment()?;
                    self.restart_interval = parse_dri(payload)?;
                }
                0xC0..=0xC2 => {
                    if self.frame.is_some() {
                        return Err(Error::Corrupt("jpeg: multiple frames"));
                    }
                    let payload = self.reader.read_segment()?;
                    self.frame = Some(parse_sof(payload, marker == 0xC2)?);
                }
                0xC3 => return Err(Error::UnsupportedFeature("jpeg: lossless JPEG")),
                0xC5..=0xC7 | 0xDE | 0xDF => {
                    return Err(Error::UnsupportedFeature("jpeg: hierarchical JPEG"))
                }
                0xC9..=0xCF => {
                    return Err(Error::UnsupportedFeature("jpeg: arithmetic-coded JPEG"))
                }
                0xDC => return Err(Error::UnsupportedFeature("jpeg: DNL height")),
                0xDA => {
                    let frame = self
                        .frame
                        .as_ref()
                        .ok_or(Error::Corrupt("jpeg: missing frame"))?;
                    let payload = self.reader.read_segment()?;
                    let scan = parse_sos(payload, frame)?;
                    validate_scan_tables(
                        &scan,
                        frame,
                        &self.quant_tables,
                        &self.dc_tables,
                        &self.ac_tables,
                    )?;
                    return Ok(Some(scan));
                }
                0xD9 => return Ok(None),
                _ => return Err(Error::Corrupt("jpeg: unexpected marker")),
            }
        }
    }
}

fn parse_sof(payload: &[u8], progressive: bool) -> Result<Frame> {
    if payload.len() < 6 {
        return Err(Error::Corrupt("jpeg: invalid frame header"));
    }
    let precision = payload[0];
    let height = u16::from_be_bytes([payload[1], payload[2]]);
    let width = u16::from_be_bytes([payload[3], payload[4]]);
    let component_count = payload[5];
    if payload.len() != 6 + 3 * usize::from(component_count) {
        return Err(Error::Corrupt("jpeg: invalid frame header"));
    }
    if component_count == 0 {
        return Err(Error::Corrupt("jpeg: invalid frame header"));
    }
    if precision != 8 {
        return Err(Error::UnsupportedFeature("jpeg: 12-bit samples"));
    }
    if component_count == 4 {
        return Err(Error::UnsupportedFeature("jpeg: CMYK/YCCK"));
    }
    if component_count != 1 && component_count != 3 {
        return Err(Error::UnsupportedFeature(
            "jpeg: unsupported component count",
        ));
    }
    if height == 0 {
        return Err(Error::UnsupportedFeature("jpeg: DNL height"));
    }

    let mut components = Vec::with_capacity(usize::from(component_count));
    let mut ids = [false; 256];
    let mut block_sum = 0u32;
    for index in 0..usize::from(component_count) {
        let base = 6 + 3 * index;
        let id = payload[base];
        let sampling = payload[base + 1];
        let quant_table = payload[base + 2];
        if ids[id as usize] {
            return Err(Error::Corrupt("jpeg: invalid frame header"));
        }
        ids[id as usize] = true;

        let h = sampling >> 4;
        let v = sampling & 0x0F;
        if !(1..=4).contains(&h) || !(1..=4).contains(&v) {
            return Err(Error::Corrupt("jpeg: invalid sampling factors"));
        }
        if quant_table > 3 {
            return Err(Error::Corrupt("jpeg: invalid frame header"));
        }
        block_sum += u32::from(h) * u32::from(v);
        components.push(Component {
            id,
            h,
            v,
            quant_table: usize::from(quant_table),
        });
    }
    if block_sum > 10 {
        return Err(Error::Corrupt("jpeg: invalid sampling factors"));
    }

    Ok(Frame {
        width,
        height,
        progressive,
        components,
    })
}

fn parse_dqt(payload: &[u8], tables: &mut [Option<[u16; 64]>; 4]) -> Result<()> {
    let mut index = 0;
    while index < payload.len() {
        let info = payload[index];
        index += 1;
        let precision = info >> 4;
        let table_id = usize::from(info & 0x0F);
        if precision > 1 || table_id > 3 {
            return Err(Error::Corrupt("jpeg: invalid table"));
        }
        let mut table = [0u16; 64];
        if precision == 0 {
            let end = index
                .checked_add(64)
                .ok_or(Error::Corrupt("jpeg: invalid table"))?;
            if end > payload.len() {
                return Err(Error::Corrupt("jpeg: invalid table"));
            }
            for k in 0..64 {
                let value = u16::from(payload[index + k]);
                if value == 0 {
                    return Err(Error::Corrupt("jpeg: invalid table"));
                }
                table[ZIGZAG[k]] = value;
            }
            index = end;
        } else {
            let end = index
                .checked_add(128)
                .ok_or(Error::Corrupt("jpeg: invalid table"))?;
            if end > payload.len() {
                return Err(Error::Corrupt("jpeg: invalid table"));
            }
            for k in 0..64 {
                let value =
                    u16::from_be_bytes([payload[index + 2 * k], payload[index + 2 * k + 1]]);
                if value == 0 {
                    return Err(Error::Corrupt("jpeg: invalid table"));
                }
                table[ZIGZAG[k]] = value;
            }
            index = end;
        }
        tables[table_id] = Some(table);
    }
    Ok(())
}

fn parse_dht(
    payload: &[u8],
    dc_tables: &mut [Option<DecodeTable>; 4],
    ac_tables: &mut [Option<DecodeTable>; 4],
) -> Result<()> {
    let mut index = 0;
    while index < payload.len() {
        let info = payload[index];
        index += 1;
        let class = info >> 4;
        let table_id = usize::from(info & 0x0F);
        if class > 1 || table_id > 3 {
            return Err(Error::Corrupt("jpeg: invalid table"));
        }
        let counts_end = index
            .checked_add(16)
            .ok_or(Error::Corrupt("jpeg: invalid table"))?;
        if counts_end > payload.len() {
            return Err(Error::Corrupt("jpeg: invalid table"));
        }
        let mut counts = [0u8; 16];
        counts.copy_from_slice(&payload[index..counts_end]);
        index = counts_end;

        let total: usize = counts.iter().map(|&count| usize::from(count)).sum();
        let symbols_end = index
            .checked_add(total)
            .ok_or(Error::Corrupt("jpeg: invalid table"))?;
        if symbols_end > payload.len() {
            return Err(Error::Corrupt("jpeg: invalid table"));
        }
        let symbols = payload[index..symbols_end].to_vec();
        index = symbols_end;

        let table = DecodeTable::from_dht(&counts, symbols)?;
        if class == 0 {
            dc_tables[table_id] = Some(table);
        } else {
            ac_tables[table_id] = Some(table);
        }
    }
    Ok(())
}

fn parse_dri(payload: &[u8]) -> Result<u16> {
    if payload.len() != 2 {
        return Err(Error::Corrupt("jpeg: invalid segment length"));
    }
    Ok(u16::from_be_bytes([payload[0], payload[1]]))
}

fn parse_sos(payload: &[u8], frame: &Frame) -> Result<Scan> {
    if payload.is_empty() {
        return Err(Error::Corrupt("jpeg: invalid segment length"));
    }
    let count = usize::from(payload[0]);
    if payload.len() != 1 + 2 * count + 3 {
        return Err(Error::Corrupt("jpeg: invalid segment length"));
    }
    if count == 0 || count > 4 {
        return Err(Error::Corrupt("jpeg: invalid scan header"));
    }

    let mut components: Vec<ScanComponent> = Vec::with_capacity(count);
    for index in 0..count {
        let component_id = payload[1 + 2 * index];
        let selectors = payload[2 + 2 * index];
        let component_index = frame
            .components
            .iter()
            .position(|component| component.id == component_id)
            .ok_or(Error::Corrupt("jpeg: unknown scan component"))?;
        if components
            .iter()
            .any(|existing| existing.index == component_index)
        {
            return Err(Error::Corrupt("jpeg: invalid scan header"));
        }
        components.push(ScanComponent {
            index: component_index,
            dc_table: usize::from(selectors >> 4),
            ac_table: usize::from(selectors & 0x0F),
        });
    }

    let spectral_start = payload[1 + 2 * count];
    let spectral_end = payload[2 + 2 * count];
    let approximation = payload[3 + 2 * count];
    let ah = approximation >> 4;
    let al = approximation & 0x0F;

    // T.81 G.1.1.1: a DC scan carries only coefficient 0, an AC scan one
    // component, and each refinement adds exactly one bit (Al <= 13 as in libjpeg).
    let valid = if frame.progressive {
        let band = if spectral_start == 0 {
            spectral_end == 0
        } else {
            spectral_start <= spectral_end && spectral_end <= 63 && count == 1
        };
        band && al <= 13 && (ah == 0 || ah == al + 1)
    } else {
        spectral_start == 0 && spectral_end == 63 && ah == 0 && al == 0
    };
    if !valid {
        return Err(Error::Corrupt("jpeg: invalid scan parameters"));
    }

    Ok(Scan {
        components,
        spectral_start,
        spectral_end,
        ah,
        al,
    })
}

/// Checks that every table the scan will use is defined. DC refinement
/// scans use no Huffman table and AC scans no DC table.
fn validate_scan_tables(
    scan: &Scan,
    frame: &Frame,
    quant_tables: &[Option<[u16; 64]>; 4],
    dc_tables: &[Option<DecodeTable>; 4],
    ac_tables: &[Option<DecodeTable>; 4],
) -> Result<()> {
    let needs_dc = scan.spectral_start == 0 && scan.ah == 0;
    let needs_ac = scan.spectral_end > 0;
    for scan_component in &scan.components {
        let component = &frame.components[scan_component.index];
        let quant_ok = quant_tables
            .get(component.quant_table)
            .is_some_and(Option::is_some);
        let dc_ok = !needs_dc
            || dc_tables
                .get(scan_component.dc_table)
                .is_some_and(Option::is_some);
        let ac_ok = !needs_ac
            || ac_tables
                .get(scan_component.ac_table)
                .is_some_and(Option::is_some);
        if !quant_ok || !dc_ok || !ac_ok {
            return Err(Error::Corrupt("jpeg: missing table"));
        }
    }
    Ok(())
}

/// Dots per inch from a JFIF `APP0`: units 1 (per inch) or 2 (per cm).
/// Units 0 is only an aspect ratio and reads as none.
fn jfif_dpi(payload: &[u8]) -> Option<(f32, f32)> {
    let &[units, x0, x1, y0, y1, ..] = payload.strip_prefix(b"JFIF\0")?.get(2..)? else {
        return None;
    };
    let scale = match units {
        1 => 1.0,
        2 => 2.54,
        _ => return None,
    };
    let (x, y) = (u16::from_be_bytes([x0, x1]), u16::from_be_bytes([y0, y1]));
    (x > 0 && y > 0).then(|| (f32::from(x) * scale, f32::from(y) * scale))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(marker: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, marker];
        out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn dht_payload(class: u8, id: u8, symbol: u8) -> Vec<u8> {
        let mut out = vec![(class << 4) | id, 1];
        out.extend_from_slice(&[0u8; 15]);
        out.push(symbol);
        out
    }

    fn minimal_header() -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8];
        out.extend(segment(0xE0, b"JFIF\0\x01\x02\x00\x00\x01\x00\x01\x00\x00"));
        out.extend(segment(0xFE, b"comment"));
        let mut dqt = vec![0x00];
        dqt.extend([1u8; 64]);
        out.extend(segment(0xDB, &dqt));
        out.extend(segment(0xC0, &[8, 0, 8, 0, 8, 1, 1, 0x11, 0]));
        out.extend(segment(0xC4, &dht_payload(0, 0, 0)));
        out.extend(segment(0xC4, &dht_payload(1, 0, 0)));
        out.extend(segment(0xDA, &[1, 1, 0x00, 0, 63, 0]));
        out
    }

    #[test]
    fn sof0_reads_height_before_width() {
        let frame = parse_sof(&[8, 0, 2, 0, 3, 1, 1, 0x11, 0], false).unwrap();
        assert_eq!(frame.height, 2);
        assert_eq!(frame.width, 3);
        assert_eq!(frame.components.len(), 1);
        assert_eq!(frame.components[0].h, 1);
        assert_eq!(frame.components[0].v, 1);
    }

    #[test]
    fn dqt_reads_eight_bit_tables_in_zigzag_order() {
        let mut payload = vec![0x00];
        payload.extend((1..=64u8).collect::<Vec<_>>());
        let mut tables = [None, None, None, None];
        parse_dqt(&payload, &mut tables).unwrap();
        let table = tables[0].unwrap();
        for k in 0..64 {
            assert_eq!(table[ZIGZAG[k]], u16::from(k as u8) + 1);
        }
    }

    #[test]
    fn rejects_zero_eight_bit_quantisation_entry() {
        let mut payload = vec![0x00];
        payload.extend([1u8; 64]);
        payload[1 + 17] = 0;
        let mut tables = [None, None, None, None];
        let err = parse_dqt(&payload, &mut tables).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: invalid table")));
    }

    #[test]
    fn rejects_zero_sixteen_bit_quantisation_entry() {
        let mut payload = vec![0x10];
        for k in 0..64u16 {
            payload.extend_from_slice(&(k + 1).to_be_bytes());
        }
        payload[1 + 2 * 33] = 0;
        payload[2 + 2 * 33] = 0;
        let mut tables = [None, None, None, None];
        let err = parse_dqt(&payload, &mut tables).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: invalid table")));
    }

    #[test]
    fn dqt_reads_sixteen_bit_tables() {
        let mut payload = vec![0x10 | 0x01];
        for k in 0..64u16 {
            payload.extend_from_slice(&(k + 1000).to_be_bytes());
        }
        let mut tables = [None, None, None, None];
        parse_dqt(&payload, &mut tables).unwrap();
        let table = tables[1].unwrap();
        assert_eq!(table[ZIGZAG[0]], 1000);
        assert_eq!(table[ZIGZAG[63]], 1063);
    }

    #[test]
    fn dht_reads_counts_and_symbols() {
        let mut dc = std::array::from_fn(|_| None);
        let mut ac = std::array::from_fn(|_| None);
        let payload = dht_payload(0, 0, 7);
        parse_dht(&payload, &mut dc, &mut ac).unwrap();
        assert!(dc[0].is_some());
        assert!(ac[0].is_none());
    }

    #[test]
    fn dri_reads_the_restart_interval() {
        assert_eq!(parse_dri(&[0x00, 0x01]).unwrap(), 1);
        assert!(parse_dri(&[0x00, 0x01, 0x00]).is_err());
    }

    fn first_scan(input: &[u8]) -> Result<(Parser<'_>, Option<Scan>)> {
        let mut parser = Parser::new(input)?;
        let scan = parser.next_scan()?;
        Ok((parser, scan))
    }

    #[test]
    fn parses_a_header_skipping_appn_and_com() {
        let header = minimal_header();
        let (parser, scan) = first_scan(&header).unwrap();
        let frame = parser.frame.as_ref().unwrap();
        assert_eq!(frame.width, 8);
        assert_eq!(frame.height, 8);
        assert!(!frame.progressive);
        assert_eq!(scan.unwrap().components.len(), 1);
        assert_eq!(parser.position(), header.len());
    }

    #[test]
    fn keeps_the_first_exif_app1_without_its_prefix() {
        let header = minimal_header();
        let mut input = header[..2].to_vec();
        input.extend(segment(0xE1, b"http://ns.adobe.com/xap/1.0/\0<x/>"));
        input.extend(segment(0xE1, b"Exif\0\0first"));
        input.extend(segment(0xE1, b"Exif\0\0second"));
        input.extend_from_slice(&header[2..]);
        let (parser, scan) = first_scan(&input).unwrap();
        assert!(scan.is_some());
        assert_eq!(parser.exif, Some(&b"first"[..]));
        assert_eq!(first_scan(&header).unwrap().0.exif, None);
    }

    #[test]
    fn rejects_missing_soi() {
        let err = first_scan(b"not a jpeg").unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: missing SOI")));
    }

    #[test]
    fn rejects_a_second_soi() {
        let err = first_scan(&[0xFF, 0xD8, 0xFF, 0xD8]).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: unexpected marker")));
    }

    #[test]
    fn rejects_truncated_length_field() {
        let err = first_scan(&[0xFF, 0xD8, 0xFF, 0xDB, 0x00]).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: truncated data")));
    }

    #[test]
    fn rejects_invalid_segment_length() {
        let err = first_scan(&[0xFF, 0xD8, 0xFF, 0xDB, 0x00, 0x01]).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("jpeg: invalid segment length")
        ));
    }

    #[test]
    fn rejects_segment_past_end() {
        let err = first_scan(&[0xFF, 0xD8, 0xFF, 0xDB, 0x00, 0x10, 0x00]).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("jpeg: invalid segment length")
        ));
    }

    #[test]
    fn eoi_ends_the_scan_sequence() {
        let (_, scan) = first_scan(&[0xFF, 0xD8, 0xFF, 0xD9]).unwrap();
        assert!(scan.is_none());
    }

    #[test]
    fn rejects_sos_before_sof() {
        let mut stream = vec![0xFF, 0xD8];
        stream.extend(segment(0xDA, &[1, 1, 0x00, 0, 63, 0]));
        let err = first_scan(&stream).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: missing frame")));
    }

    #[test]
    fn rejects_a_second_frame_header() {
        let mut stream = vec![0xFF, 0xD8];
        stream.extend(segment(0xC0, &[8, 0, 8, 0, 8, 1, 1, 0x11, 0]));
        stream.extend(segment(0xC2, &[8, 0, 8, 0, 8, 1, 1, 0x11, 0]));
        let err = first_scan(&stream).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: multiple frames")));
    }

    #[test]
    fn sof1_is_sequential_and_sof2_is_progressive() {
        for (marker, progressive) in [(0xC1, false), (0xC2, true)] {
            let mut stream = vec![0xFF, 0xD8];
            stream.extend(segment(marker, &[8, 0, 8, 0, 8, 1, 1, 0x11, 0]));
            stream.extend_from_slice(&[0xFF, 0xD9]);
            let (parser, _) = first_scan(&stream).unwrap();
            assert_eq!(parser.frame.unwrap().progressive, progressive);
        }
    }

    #[test]
    fn other_frame_types_stay_unsupported() {
        let cases: [(u8, &str); 7] = [
            (0xC3, "jpeg: lossless JPEG"),
            (0xC5, "jpeg: hierarchical JPEG"),
            (0xC6, "jpeg: hierarchical JPEG"),
            (0xC7, "jpeg: hierarchical JPEG"),
            (0xC9, "jpeg: arithmetic-coded JPEG"),
            (0xCA, "jpeg: arithmetic-coded JPEG"),
            (0xCB, "jpeg: arithmetic-coded JPEG"),
        ];
        for (marker, expected) in cases {
            let mut stream = vec![0xFF, 0xD8];
            stream.extend(segment(marker, &[8, 0, 8, 0, 8, 1, 1, 0x11, 0]));
            match first_scan(&stream) {
                Err(Error::UnsupportedFeature(message)) => assert_eq!(message, expected),
                other => panic!("marker {marker:#04X}: {:?}", other.err()),
            }
        }
    }

    #[test]
    fn rejects_bad_sampling_factors() {
        let zero = parse_sof(&[8, 0, 8, 0, 8, 1, 1, 0x00, 0], false).unwrap_err();
        assert!(matches!(
            zero,
            Error::Corrupt("jpeg: invalid sampling factors")
        ));
        let too_many = parse_sof(&[8, 0, 8, 0, 8, 1, 1, 0x44, 0], false).unwrap_err();
        assert!(matches!(
            too_many,
            Error::Corrupt("jpeg: invalid sampling factors")
        ));
    }

    #[test]
    fn rejects_unsupported_frame_types() {
        let four = parse_sof(
            &[
                8, 0, 8, 0, 8, 4, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0, 4, 0x11, 0,
            ],
            false,
        )
        .unwrap_err();
        assert!(matches!(four, Error::UnsupportedFeature("jpeg: CMYK/YCCK")));
        let twelve = parse_sof(&[12, 0, 8, 0, 8, 1, 1, 0x11, 0], false).unwrap_err();
        assert!(matches!(
            twelve,
            Error::UnsupportedFeature("jpeg: 12-bit samples")
        ));
        let five = parse_sof(
            &[
                8, 0, 8, 0, 8, 5, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0, 4, 0x11, 0, 5, 0x11, 0,
            ],
            false,
        )
        .unwrap_err();
        assert!(matches!(
            five,
            Error::UnsupportedFeature("jpeg: unsupported component count")
        ));
    }

    #[test]
    fn rejects_zero_height_as_dnl() {
        let err = parse_sof(&[8, 0, 0, 0, 8, 1, 1, 0x11, 0], false).unwrap_err();
        assert!(matches!(err, Error::UnsupportedFeature("jpeg: DNL height")));
    }

    fn three_component_frame(progressive: bool) -> Frame {
        let component = |id, quant_table| Component {
            id,
            h: 1,
            v: 1,
            quant_table,
        };
        Frame {
            width: 8,
            height: 8,
            progressive,
            components: vec![component(1, 0), component(2, 1), component(3, 1)],
        }
    }

    #[test]
    fn accepts_non_interleaved_sequential_scan() {
        let frame = three_component_frame(false);
        let scan = parse_sos(&[1, 2, 0x11, 0, 63, 0], &frame).unwrap();
        assert_eq!(scan.components.len(), 1);
        assert_eq!(scan.components[0].index, 1);
        assert_eq!(scan.components[0].dc_table, 1);
    }

    #[test]
    fn rejects_non_sequential_parameters_in_a_sequential_frame() {
        let frame = three_component_frame(false);
        for parameters in [[1, 5, 0], [0, 62, 0], [0, 63, 0x10], [0, 63, 0x01]] {
            let mut payload = vec![1, 1, 0x00];
            payload.extend_from_slice(&parameters);
            let err = parse_sos(&payload, &frame).unwrap_err();
            assert!(
                matches!(err, Error::Corrupt("jpeg: invalid scan parameters")),
                "{parameters:?}"
            );
        }
    }

    #[test]
    fn accepts_valid_progressive_scans() {
        let frame = three_component_frame(true);
        let dc_first = parse_sos(&[3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 0, 0x01], &frame).unwrap();
        assert_eq!(dc_first.components.len(), 3);
        assert_eq!((dc_first.ah, dc_first.al), (0, 1));
        let dc_refine = parse_sos(&[1, 1, 0x00, 0, 0, 0x10], &frame).unwrap();
        assert_eq!((dc_refine.ah, dc_refine.al), (1, 0));
        let ac_first = parse_sos(&[1, 1, 0x00, 1, 5, 0x02], &frame).unwrap();
        assert_eq!((ac_first.spectral_start, ac_first.spectral_end), (1, 5));
        let ac_refine = parse_sos(&[1, 1, 0x00, 6, 63, 0x21], &frame).unwrap();
        assert_eq!((ac_refine.ah, ac_refine.al), (2, 1));
        parse_sos(&[1, 1, 0x00, 63, 63, 0x0D], &frame).unwrap();
    }

    #[test]
    fn rejects_invalid_progressive_scan_parameters() {
        let frame = three_component_frame(true);
        let cases: [&[u8]; 9] = [
            &[1, 1, 0x00, 0, 5, 0x00],                    // DC scan with AC band
            &[1, 1, 0x00, 6, 5, 0x00],                    // Ss > Se
            &[1, 1, 0x00, 1, 64, 0x00],                   // Se past 63
            &[1, 1, 0x00, 64, 64, 0x00],                  // Ss past 63
            &[3, 1, 0x00, 2, 0x11, 3, 0x11, 1, 63, 0x00], // interleaved AC
            &[1, 1, 0x00, 1, 63, 0x20],                   // Ah = 2, Al = 0
            &[1, 1, 0x00, 1, 63, 0x12],                   // Al > Ah - 1
            &[1, 1, 0x00, 0, 0, 0x0E],                    // Al = 14
            &[1, 1, 0x00, 0, 0, 0xFE],                    // Ah = 15, Al = 14
        ];
        for payload in cases {
            let err = parse_sos(payload, &frame).unwrap_err();
            assert!(
                matches!(err, Error::Corrupt("jpeg: invalid scan parameters")),
                "{payload:?}: {err:?}"
            );
        }
    }

    #[test]
    fn rejects_empty_oversized_and_duplicate_scan_component_lists() {
        let frame = three_component_frame(true);
        let cases: [&[u8]; 3] = [
            &[0, 0, 0, 0],
            &[5, 1, 0, 2, 0, 3, 0, 1, 0, 2, 0, 0, 0, 0],
            &[2, 1, 0x00, 1, 0x00, 0, 0, 0],
        ];
        for payload in cases {
            let err = parse_sos(payload, &frame).unwrap_err();
            assert!(
                matches!(err, Error::Corrupt("jpeg: invalid scan header")),
                "{payload:?}: {err:?}"
            );
        }
    }

    #[test]
    fn only_tables_the_scan_uses_must_exist() {
        let frame = three_component_frame(true);
        let quant = [Some([1u16; 64]), Some([1u16; 64]), None, None];
        let table =
            || DecodeTable::from_dht(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], vec![0]);
        let dc: [Option<DecodeTable>; 4] = [Some(table().unwrap()), None, None, None];
        let ac: [Option<DecodeTable>; 4] = [Some(table().unwrap()), None, None, None];

        // DC refinement needs no Huffman table, even with bogus selectors.
        let refine = parse_sos(&[1, 1, 0xFF, 0, 0, 0x10], &frame).unwrap();
        validate_scan_tables(&refine, &frame, &quant, &dc, &ac).unwrap();
        // An AC scan ignores its DC selector but needs its AC table.
        let ac_scan = parse_sos(&[1, 1, 0xF0, 1, 63, 0], &frame).unwrap();
        validate_scan_tables(&ac_scan, &frame, &quant, &dc, &ac).unwrap();
        let undefined = parse_sos(&[1, 1, 0x01, 1, 63, 0], &frame).unwrap();
        let err = validate_scan_tables(&undefined, &frame, &quant, &dc, &ac).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: missing table")));
        let undefined_dc = parse_sos(&[1, 1, 0x10, 0, 0, 0], &frame).unwrap();
        let err = validate_scan_tables(&undefined_dc, &frame, &quant, &dc, &ac).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: missing table")));
    }
}
