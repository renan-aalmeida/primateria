//! Marker and segment parsing for the baseline header, ending at `SOS`.

use midas_core::{Error, Result};

use crate::huffman::DecodeTable;
use crate::quant::ZIGZAG;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Component {
    pub id: u8,
    pub h: u8,
    pub v: u8,
    pub quant_table: usize,
}

#[derive(Debug)]
pub(crate) struct Frame {
    pub width: u16,
    pub height: u16,
    pub components: Vec<Component>,
}

#[derive(Debug)]
pub(crate) struct ScanComponent {
    pub index: usize,
    pub dc_table: usize,
    pub ac_table: usize,
}

#[derive(Debug)]
pub(crate) struct ParsedHeader {
    pub frame: Frame,
    pub quant_tables: [Option<[u16; 64]>; 4],
    pub dc_tables: [Option<DecodeTable>; 4],
    pub ac_tables: [Option<DecodeTable>; 4],
    pub scan: Vec<ScanComponent>,
    pub restart_interval: u16,
    pub entropy_start: usize,
}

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

    fn position(&self) -> usize {
        self.pos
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

pub(crate) fn parse_header(input: &[u8]) -> Result<ParsedHeader> {
    let mut reader = MarkerReader::new(input)?;
    let mut frame: Option<Frame> = None;
    let mut quant_tables: [Option<[u16; 64]>; 4] = [None, None, None, None];
    let mut dc_tables: [Option<DecodeTable>; 4] = std::array::from_fn(|_| None);
    let mut ac_tables: [Option<DecodeTable>; 4] = std::array::from_fn(|_| None);
    let mut restart_interval = 0u16;

    loop {
        let marker = reader.next_marker()?;
        match marker {
            // APPn, COM, JPGn: skipped by length.
            0xE0..=0xFE => reader.skip_segment()?,
            // TEM carries no length.
            0x01 => {}
            0xDB => {
                let payload = reader.read_segment()?;
                parse_dqt(payload, &mut quant_tables)?;
            }
            0xC4 => {
                let payload = reader.read_segment()?;
                parse_dht(payload, &mut dc_tables, &mut ac_tables)?;
            }
            0xDD => {
                let payload = reader.read_segment()?;
                restart_interval = parse_dri(payload)?;
            }
            0xC0 => {
                let payload = reader.read_segment()?;
                frame = Some(parse_sof0(payload)?);
            }
            0xC2 | 0xC6 | 0xCA | 0xCE => {
                return Err(Error::UnsupportedFeature("jpeg: progressive JPEG"))
            }
            0xC9 | 0xCD | 0xCC => {
                return Err(Error::UnsupportedFeature("jpeg: arithmetic-coded JPEG"))
            }
            0xC1 | 0xC3 | 0xC5 | 0xC7 | 0xCB | 0xCF => {
                return Err(Error::UnsupportedFeature("jpeg: unsupported frame type"))
            }
            0xDC => return Err(Error::UnsupportedFeature("jpeg: DNL height")),
            0xDE | 0xDF => return Err(Error::UnsupportedFeature("jpeg: hierarchical JPEG")),
            0xDA => {
                let frame = frame.ok_or(Error::Corrupt("jpeg: missing frame"))?;
                let payload = reader.read_segment()?;
                let scan = parse_sos(payload, &frame)?;
                validate_scan_tables(&scan, &frame, &quant_tables, &dc_tables, &ac_tables)?;
                return Ok(ParsedHeader {
                    frame,
                    quant_tables,
                    dc_tables,
                    ac_tables,
                    scan,
                    restart_interval,
                    entropy_start: reader.position(),
                });
            }
            0xD9 => return Err(Error::Corrupt("jpeg: missing scan")),
            0xD0..=0xD8 => return Err(Error::Corrupt("jpeg: unexpected marker")),
            _ => return Err(Error::Corrupt("jpeg: unexpected marker")),
        }
    }
}

fn parse_sof0(payload: &[u8]) -> Result<Frame> {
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

fn parse_sos(payload: &[u8], frame: &Frame) -> Result<Vec<ScanComponent>> {
    if payload.is_empty() {
        return Err(Error::Corrupt("jpeg: invalid segment length"));
    }
    let count = usize::from(payload[0]);
    if payload.len() != 1 + 2 * count + 3 {
        return Err(Error::Corrupt("jpeg: invalid segment length"));
    }

    let mut scan = Vec::with_capacity(count);
    for index in 0..count {
        let component_id = payload[1 + 2 * index];
        let selectors = payload[2 + 2 * index];
        let dc_table = usize::from(selectors >> 4);
        let ac_table = usize::from(selectors & 0x0F);
        let component_index = frame
            .components
            .iter()
            .position(|component| component.id == component_id)
            .ok_or(Error::Corrupt("jpeg: unknown scan component"))?;
        scan.push(ScanComponent {
            index: component_index,
            dc_table,
            ac_table,
        });
    }

    let spectral_start = payload[1 + 2 * count];
    let spectral_end = payload[2 + 2 * count];
    let approximation = payload[3 + 2 * count];
    let ah = approximation >> 4;
    let al = approximation & 0x0F;

    if count != frame.components.len() {
        return Err(Error::UnsupportedFeature("jpeg: non-interleaved scan"));
    }
    if spectral_start != 0 || spectral_end != 63 || ah != 0 || al != 0 {
        return Err(Error::UnsupportedFeature("jpeg: non-baseline scan"));
    }

    Ok(scan)
}

fn validate_scan_tables(
    scan: &[ScanComponent],
    frame: &Frame,
    quant_tables: &[Option<[u16; 64]>; 4],
    dc_tables: &[Option<DecodeTable>; 4],
    ac_tables: &[Option<DecodeTable>; 4],
) -> Result<()> {
    for scan_component in scan {
        let component = &frame.components[scan_component.index];
        let quant_ok = quant_tables
            .get(component.quant_table)
            .is_some_and(Option::is_some);
        let dc_ok = dc_tables
            .get(scan_component.dc_table)
            .is_some_and(Option::is_some);
        let ac_ok = ac_tables
            .get(scan_component.ac_table)
            .is_some_and(Option::is_some);
        if !quant_ok || !dc_ok || !ac_ok {
            return Err(Error::Corrupt("jpeg: missing table"));
        }
    }
    Ok(())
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
        let frame = parse_sof0(&[8, 0, 2, 0, 3, 1, 1, 0x11, 0]).unwrap();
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

    #[test]
    fn parses_a_header_skipping_appn_and_com() {
        let header = minimal_header();
        let parsed = parse_header(&header).unwrap();
        assert_eq!(parsed.frame.width, 8);
        assert_eq!(parsed.frame.height, 8);
        assert_eq!(parsed.scan.len(), 1);
        assert_eq!(parsed.entropy_start, header.len());
    }

    #[test]
    fn rejects_missing_soi() {
        let err = parse_header(b"not a jpeg").unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: missing SOI")));
    }

    #[test]
    fn rejects_a_second_soi() {
        let err = parse_header(&[0xFF, 0xD8, 0xFF, 0xD8]).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: unexpected marker")));
    }

    #[test]
    fn rejects_truncated_length_field() {
        let err = parse_header(&[0xFF, 0xD8, 0xFF, 0xDB, 0x00]).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: truncated data")));
    }

    #[test]
    fn rejects_invalid_segment_length() {
        let err = parse_header(&[0xFF, 0xD8, 0xFF, 0xDB, 0x00, 0x01]).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("jpeg: invalid segment length")
        ));
    }

    #[test]
    fn rejects_segment_past_end() {
        let err = parse_header(&[0xFF, 0xD8, 0xFF, 0xDB, 0x00, 0x10, 0x00]).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("jpeg: invalid segment length")
        ));
    }

    #[test]
    fn rejects_eoi_before_sos() {
        let err = parse_header(&[0xFF, 0xD8, 0xFF, 0xD9]).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: missing scan")));
    }

    #[test]
    fn rejects_sos_before_sof() {
        let mut stream = vec![0xFF, 0xD8];
        stream.extend(segment(0xDA, &[1, 1, 0x00, 0, 63, 0]));
        let err = parse_header(&stream).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: missing frame")));
    }

    #[test]
    fn rejects_bad_sampling_factors() {
        let zero = parse_sof0(&[8, 0, 8, 0, 8, 1, 1, 0x00, 0]).unwrap_err();
        assert!(matches!(
            zero,
            Error::Corrupt("jpeg: invalid sampling factors")
        ));
        let too_many = parse_sof0(&[8, 0, 8, 0, 8, 1, 1, 0x44, 0]).unwrap_err();
        assert!(matches!(
            too_many,
            Error::Corrupt("jpeg: invalid sampling factors")
        ));
    }

    #[test]
    fn rejects_unsupported_frame_types() {
        let four = parse_sof0(&[
            8, 0, 8, 0, 8, 4, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0, 4, 0x11, 0,
        ])
        .unwrap_err();
        assert!(matches!(four, Error::UnsupportedFeature("jpeg: CMYK/YCCK")));
        let twelve = parse_sof0(&[12, 0, 8, 0, 8, 1, 1, 0x11, 0]).unwrap_err();
        assert!(matches!(
            twelve,
            Error::UnsupportedFeature("jpeg: 12-bit samples")
        ));
        let five = parse_sof0(&[
            8, 0, 8, 0, 8, 5, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0, 4, 0x11, 0, 5, 0x11, 0,
        ])
        .unwrap_err();
        assert!(matches!(
            five,
            Error::UnsupportedFeature("jpeg: unsupported component count")
        ));
    }

    #[test]
    fn rejects_zero_height_as_dnl() {
        let err = parse_sof0(&[8, 0, 0, 0, 8, 1, 1, 0x11, 0]).unwrap_err();
        assert!(matches!(err, Error::UnsupportedFeature("jpeg: DNL height")));
    }

    #[test]
    fn rejects_non_interleaved_scan() {
        let frame = Frame {
            width: 8,
            height: 8,
            components: vec![
                Component {
                    id: 1,
                    h: 1,
                    v: 1,
                    quant_table: 0,
                },
                Component {
                    id: 2,
                    h: 1,
                    v: 1,
                    quant_table: 1,
                },
                Component {
                    id: 3,
                    h: 1,
                    v: 1,
                    quant_table: 1,
                },
            ],
        };
        let err = parse_sos(&[1, 1, 0x00, 0, 63, 0], &frame).unwrap_err();
        assert!(matches!(
            err,
            Error::UnsupportedFeature("jpeg: non-interleaved scan")
        ));
    }

    #[test]
    fn rejects_non_baseline_scan() {
        let frame = Frame {
            width: 8,
            height: 8,
            components: vec![Component {
                id: 1,
                h: 1,
                v: 1,
                quant_table: 0,
            }],
        };
        let err = parse_sos(&[1, 1, 0x00, 1, 5, 0], &frame).unwrap_err();
        assert!(matches!(
            err,
            Error::UnsupportedFeature("jpeg: non-baseline scan")
        ));
    }
}
