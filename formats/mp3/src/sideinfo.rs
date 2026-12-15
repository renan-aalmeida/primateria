//! Layer III side information (ISO/IEC 11172-3 2.4.1.7, 13818-3 2.4.1.7).

use crate::bands::LONG_START;
use crate::bits::BitReader;
use crate::header::Header;

/// One granule of one channel.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Granule {
    /// Bits of scalefactors and Huffman data.
    pub part2_3_length: usize,
    /// Pairs in the big-values region, at most 288.
    pub big_values: usize,
    pub global_gain: i32,
    pub scalefac_compress: u32,
    /// 0 normal, 1 start, 2 short, 3 stop.
    pub block_type: u8,
    /// Short blocks whose two lowest subbands are long.
    pub mixed: bool,
    pub table_select: [u8; 3],
    pub subblock_gain: [i32; 3],
    /// Ends of Huffman regions 0 and 1, in lines.
    pub region_end: [usize; 2],
    pub preflag: bool,
    pub scalefac_scale: bool,
    pub count1_table: usize,
}

impl Granule {
    /// Long scalefactor bands before the short ones: all 22 for long blocks,
    /// none for short blocks, and ffmpeg's 8 (MPEG-1) or 6 (LSF) for mixed
    /// blocks, which covers 36 lines (72 at 8 kHz).
    pub fn long_end(&self, lsf: bool) -> usize {
        match (self.block_type, self.mixed, lsf) {
            (2, false, _) => 0,
            (2, true, false) => 8,
            (2, true, true) => 6,
            _ => 22,
        }
    }

    /// First short scalefactor band: 13 (none) for long blocks.
    pub fn short_start(&self) -> usize {
        match (self.block_type, self.mixed) {
            (2, false) => 0,
            (2, true) => 3,
            _ => 13,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SideInfo {
    /// Bytes of main data taken from earlier frames (the bit reservoir).
    pub main_data_begin: usize,
    /// Per channel, MPEG-1 only: scalefactor groups granule 1 reuses.
    pub scfsi: [u8; 2],
    /// `[granule][channel]`; LSF frames have one granule.
    pub granules: [[Granule; 2]; 2],
}

/// The side information of a frame; `bytes` starts right after the header
/// (and CRC). `None` for values the standard forbids: more than 288
/// big-value pairs, or window switching with block type 0, as ffmpeg does.
pub(crate) fn parse(bytes: &[u8], header: &Header) -> Option<SideInfo> {
    let mut r = BitReader::new(bytes);
    let lsf = header.lsf();
    let channels = header.channels();
    let mut info = SideInfo::default();
    if lsf {
        info.main_data_begin = r.read(8) as usize;
        r.read(if channels == 1 { 1 } else { 2 });
    } else {
        info.main_data_begin = r.read(9) as usize;
        r.read(if channels == 1 { 5 } else { 3 });
        for scfsi in info.scfsi.iter_mut().take(channels) {
            *scfsi = r.read(4) as u8;
        }
    }
    let rate = header.rate_index;
    for gr in 0..if lsf { 1 } else { 2 } {
        for ch in 0..channels {
            let g = &mut info.granules[gr][ch];
            g.part2_3_length = r.read(12) as usize;
            g.big_values = r.read(9) as usize;
            if g.big_values > 288 {
                return None;
            }
            g.global_gain = r.read(8) as i32;
            g.scalefac_compress = r.read(if lsf { 9 } else { 4 });
            if r.bit() == 1 {
                g.block_type = r.read(2) as u8;
                if g.block_type == 0 {
                    return None;
                }
                g.mixed = r.bit() == 1;
                g.table_select = [r.read(5) as u8, r.read(5) as u8, 0];
                for gain in &mut g.subblock_gain {
                    *gain = r.read(3) as i32;
                }
                // ffmpeg's region0 for switched windows: 36 lines, 72 for
                // short blocks at 8 kHz, and for start/stop blocks the 8th
                // long band (36, 54 or 108 lines).
                let region0 = match (g.block_type, rate) {
                    (2, 8) => 72,
                    (2, _) => 36,
                    (_, 0..=2) => 36,
                    (_, 8) => 108,
                    _ => 54,
                };
                g.region_end = [region0, 576];
            } else {
                g.table_select = [r.read(5) as u8, r.read(5) as u8, r.read(5) as u8];
                let region0 = r.read(4) as usize;
                let region1 = r.read(3) as usize;
                g.region_end = [
                    usize::from(LONG_START[rate][region0 + 1]),
                    usize::from(LONG_START[rate][(region0 + region1 + 2).min(22)]),
                ];
            }
            if !lsf {
                g.preflag = r.bit() == 1;
            }
            g.scalefac_scale = r.bit() == 1;
            g.count1_table = r.bit();
        }
    }
    Some(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::header::parse as parse_header;

    /// Packs `(value, bits)` fields MSB first.
    fn pack(fields: &[(u32, u32)]) -> Vec<u8> {
        let mut out = Vec::new();
        let (mut acc, mut n) = (0u64, 0);
        for &(value, bits) in fields {
            acc = (acc << bits) | u64::from(value);
            n += bits;
            while n >= 8 {
                out.push((acc >> (n - 8)) as u8);
                n -= 8;
            }
        }
        if n > 0 {
            out.push((acc << (8 - n)) as u8);
        }
        out
    }

    #[test]
    fn parses_an_lsf_mono_short_block_granule() {
        // MPEG-2 22.05 kHz mono.
        let header = parse_header(&[0xFF, 0xF3, 0x50, 0xC4]).unwrap();
        let bytes = pack(&[
            (200, 8),
            (0, 1), // main_data_begin, private
            (1000, 12),
            (100, 9),
            (180, 8),
            (501, 9), // part2_3, big_values, gain, compress
            (1, 1),
            (2, 2),
            (1, 1),
            (15, 5),
            (24, 5),
            (1, 3),
            (2, 3),
            (7, 3),
            (1, 1),
            (0, 1), // scalefac_scale, count1table
        ]);
        let info = parse(&bytes, &header).unwrap();
        assert_eq!(info.main_data_begin, 200);
        let g = info.granules[0][0];
        assert_eq!(
            (g.part2_3_length, g.big_values, g.global_gain),
            (1000, 100, 180)
        );
        assert_eq!((g.scalefac_compress, g.block_type, g.mixed), (501, 2, true));
        assert_eq!((g.table_select, g.subblock_gain), ([15, 24, 0], [1, 2, 7]));
        assert_eq!(g.region_end, [36, 576]);
        assert_eq!(
            (g.scalefac_scale, g.count1_table, g.preflag),
            (true, 0, false)
        );
        assert_eq!((g.long_end(true), g.short_start()), (6, 3));
    }

    #[test]
    fn parses_mpeg1_long_regions_and_rejects_bad_values() {
        let header = parse_header(&[0xFF, 0xFB, 0x90, 0xC4]).unwrap();
        let granule = |big_values, switching: (u32, u32)| {
            let mut f = vec![(big_values, 9), (0, 8), (0, 4), switching];
            if switching == (0, 1) {
                f.extend([(1, 5), (2, 5), (3, 5), (3, 4), (2, 3)]);
            } else {
                f.extend([(0, 2), (0, 1), (0, 10), (0, 9)]);
            }
            f.extend([(1, 1), (0, 1), (1, 1)]);
            f
        };
        let frame = |gr0: Vec<(u32, u32)>| {
            let mut f = vec![(0, 9), (0, 5), (0b1010, 4), (0, 12)];
            f.extend(gr0);
            f.push((0, 12));
            f.extend(granule(0, (0, 1)));
            pack(&f)
        };
        let info = parse(&frame(granule(10, (0, 1))), &header).unwrap();
        assert_eq!(info.scfsi[0], 0b1010);
        let g = info.granules[0][0];
        assert_eq!(g.region_end, [16, 30]);
        assert_eq!((g.preflag, g.count1_table, g.block_type), (true, 1, 0));
        assert!(parse(&frame(granule(289, (0, 1))), &header).is_none());
        // Window switching with block type 0.
        assert!(parse(&frame(granule(10, (1, 1))), &header).is_none());
    }
}
