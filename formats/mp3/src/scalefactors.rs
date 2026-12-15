//! Scalefactors, the "part 2" of each granule (ISO/IEC 11172-3 2.4.2.7,
//! 13818-3 2.4.3.2).

use crate::bits::BitReader;
use crate::sideinfo::Granule;

/// ffmpeg's flat layout: one value per long band below `long_end`, then
/// three (one per window) per short band from `short_start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Scalefactors {
    pub values: [u8; 40],
    /// LSF intensity stereo: the value is its field's maximum, `2^slen - 1`
    /// with `slen > 0`, which marks an illegal intensity position.
    pub illegal: [bool; 40],
}

impl Default for Scalefactors {
    fn default() -> Self {
        Scalefactors {
            values: [0; 40],
            illegal: [false; 40],
        }
    }
}

/// MPEG-1 `slen1`, `slen2` by `scalefac_compress`.
const SLEN: [[u32; 16]; 2] = [
    [0, 0, 0, 0, 3, 1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4],
    [0, 1, 2, 3, 0, 1, 2, 3, 1, 2, 3, 1, 2, 3, 2, 3],
];

/// MPEG-1 scalefactors. `scfsi` (granule 1 of long blocks only) copies the
/// groups of bands 0-5, 6-10, 11-15 and 16-20 from `granule0`.
pub(crate) fn read_mpeg1(
    r: &mut BitReader<'_>,
    g: &Granule,
    scfsi: u8,
    granule0: &Scalefactors,
) -> Scalefactors {
    let compress = g.scalefac_compress as usize & 15;
    let (slen1, slen2) = (SLEN[0][compress], SLEN[1][compress]);
    let mut sf = Scalefactors::default();
    if g.block_type == 2 {
        let first = if g.mixed { 17 } else { 18 };
        for (j, value) in sf.values[..first + 18].iter_mut().enumerate() {
            *value = r.read(if j < first { slen1 } else { slen2 }) as u8;
        }
    } else {
        let mut j = 0;
        for (group, len) in [6, 5, 5, 5].into_iter().enumerate() {
            let slen = if group < 2 { slen1 } else { slen2 };
            for _ in 0..len {
                sf.values[j] = if scfsi & (8 >> group) != 0 {
                    granule0.values[j]
                } else {
                    r.read(slen) as u8
                };
                j += 1;
            }
        }
    }
    sf
}

/// Scalefactors per partition, `[table][block kind][partition]`: block kind
/// is long, short or mixed (ISO/IEC 13818-3 table B.1; short counts are
/// values, three per band).
#[rustfmt::skip]
const LSF_COUNTS: [[[usize; 4]; 3]; 6] = [
    [[6, 5, 5, 5], [9, 9, 9, 9], [6, 9, 9, 9]],
    [[6, 5, 7, 3], [9, 9, 12, 6], [6, 9, 12, 6]],
    [[11, 10, 0, 0], [18, 18, 0, 0], [15, 18, 0, 0]],
    [[7, 7, 7, 0], [12, 12, 12, 0], [6, 15, 12, 0]],
    [[6, 6, 6, 3], [12, 9, 9, 6], [6, 12, 9, 6]],
    [[8, 8, 5, 0], [15, 12, 9, 0], [6, 18, 9, 0]],
];

/// LSF scalefactors. `intensity` is set for the right channel of an
/// intensity-stereo frame, whose scalefactors are intensity positions.
/// Sets `g.preflag` for `scalefac_compress >= 500` outside that case.
pub(crate) fn read_lsf(r: &mut BitReader<'_>, g: &mut Granule, intensity: bool) -> Scalefactors {
    let kind = match (g.block_type, g.mixed) {
        (2, false) => 1,
        (2, true) => 2,
        _ => 0,
    };
    // slen of the four partitions, from scalefac_compress in mixed radix.
    let split = |v: u32, n1: u32, n2: u32, n3: u32| {
        let (s3, v) = if n3 > 0 { (v % n3, v / n3) } else { (0, v) };
        let (s2, v) = if n2 > 0 { (v % n2, v / n2) } else { (0, v) };
        [v / n1, v % n1, s2, s3]
    };
    let sfc = g.scalefac_compress;
    let (slen, table) = if intensity {
        let sfc = sfc >> 1;
        match sfc {
            0..=179 => (split(sfc, 6, 6, 0), 3),
            180..=243 => (split(sfc - 180, 4, 4, 0), 4),
            _ => (split(sfc - 244, 3, 0, 0), 5),
        }
    } else {
        match sfc {
            0..=399 => (split(sfc, 5, 4, 4), 0),
            400..=499 => (split(sfc - 400, 5, 4, 0), 1),
            _ => {
                g.preflag = true;
                (split(sfc - 500, 3, 0, 0), 2)
            }
        }
    };
    let mut sf = Scalefactors::default();
    let mut j = 0;
    for (part, &count) in LSF_COUNTS[table][kind].iter().enumerate() {
        let bits = slen[part];
        for _ in 0..count {
            let value = r.read(bits);
            sf.values[j] = value as u8;
            sf.illegal[j] = intensity && bits > 0 && value == (1 << bits) - 1;
            j += 1;
        }
    }
    sf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpeg1_long_reads_groups_and_copies_with_scfsi() {
        // slen1 = 3, slen2 = 2 (scalefac_compress 12).
        let g = Granule {
            scalefac_compress: 12,
            ..Granule::default()
        };
        let bits: Vec<u8> = vec![0xFF; 16];
        let mut granule0 = Scalefactors::default();
        granule0.values[..21].copy_from_slice(&[9; 21]);
        let mut r = BitReader::new(&bits);
        let sf = read_mpeg1(&mut r, &g, 0b0101, &granule0);
        assert_eq!(&sf.values[..6], &[7; 6]);
        assert_eq!(&sf.values[6..11], &[9; 5]);
        assert_eq!(&sf.values[11..16], &[3; 5]);
        assert_eq!(&sf.values[16..22], &[9, 9, 9, 9, 9, 0]);
        assert_eq!(r.pos(), 6 * 3 + 5 * 2);
    }

    #[test]
    fn mpeg1_short_and_mixed_counts() {
        let bits = vec![0xFF; 16];
        for (mixed, slen1_values) in [(false, 18), (true, 17)] {
            let g = Granule {
                scalefac_compress: 15,
                block_type: 2,
                mixed,
                ..Granule::default()
            };
            let mut r = BitReader::new(&bits);
            let sf = read_mpeg1(&mut r, &g, 0, &Scalefactors::default());
            assert_eq!(r.pos(), slen1_values * 4 + 18 * 3);
            assert_eq!(sf.values[slen1_values - 1], 15);
            assert_eq!(sf.values[slen1_values], 7);
            assert_eq!(sf.values[slen1_values + 18], 0);
        }
    }

    #[test]
    fn lsf_partitions_follow_scalefac_compress() {
        let bits = vec![0xFF; 32];
        // 271 = (3 * 5 + 1) * 16 + 3 * 4 + 3: slen 3, 1, 3, 3.
        let mut g = Granule {
            scalefac_compress: 271,
            ..Granule::default()
        };
        let mut r = BitReader::new(&bits);
        let sf = read_lsf(&mut r, &mut g, false);
        assert_eq!(r.pos(), 6 * 3 + 5 + 5 * 3 + 5 * 3);
        assert_eq!((sf.values[0], sf.values[6], sf.values[11]), (7, 1, 7));
        assert!(!g.preflag && !sf.illegal[0]);
        // >= 500: two partitions, preflag.
        let mut g = Granule {
            scalefac_compress: 500 + 3 * 2 + 1,
            ..Granule::default()
        };
        let mut r = BitReader::new(&bits);
        read_lsf(&mut r, &mut g, false);
        assert!(g.preflag);
        assert_eq!(r.pos(), 11 * 2 + 10);
    }

    #[test]
    fn lsf_intensity_marks_maximum_values_illegal() {
        // Right channel, short blocks, (180 + 4 * 4 + 2) << 1 | 1: slen 1, 0, 2.
        let mut g = Granule {
            scalefac_compress: ((180 + 16 + 2) << 1) | 1,
            block_type: 2,
            ..Granule::default()
        };
        let bits = [0b1011_0110, 0b1111_1111, 0xFF, 0xFF];
        let mut r = BitReader::new(&bits);
        let sf = read_lsf(&mut r, &mut g, true);
        assert_eq!(r.pos(), 12 + 9 * 2);
        assert_eq!(&sf.values[..4], &[1, 0, 1, 1]);
        assert_eq!(&sf.illegal[..4], &[true, false, true, true]);
        // slen 0: value 0, a legal position.
        assert_eq!((sf.values[12], sf.illegal[12]), (0, false));
        assert_eq!((sf.values[21], sf.illegal[21]), (3, true));
        assert!(!g.preflag);
    }
}
