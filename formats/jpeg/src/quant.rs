//! Zig-zag ordering, the Annex K quantisation tables, and the libjpeg
//! quality-scaling curve.

/// Maps a zig-zag position to a natural (row-major) coefficient index.
pub(crate) const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, //
    17, 24, 32, 25, 18, 11, 4, 5, //
    12, 19, 26, 33, 40, 48, 41, 34, //
    27, 20, 13, 6, 7, 14, 21, 28, //
    35, 42, 49, 56, 57, 50, 43, 36, //
    29, 22, 15, 23, 30, 37, 44, 51, //
    58, 59, 52, 45, 38, 31, 39, 46, //
    53, 60, 61, 54, 47, 55, 62, 63, //
];

/// Annex K.1 luminance quantisation table, natural order.
pub(crate) const ANNEX_K_LUMA: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, //
    12, 12, 14, 19, 26, 58, 60, 55, //
    14, 13, 16, 24, 40, 57, 69, 56, //
    14, 17, 22, 29, 51, 87, 80, 62, //
    18, 22, 37, 56, 68, 109, 103, 77, //
    24, 35, 55, 64, 81, 104, 113, 92, //
    49, 64, 78, 87, 103, 121, 120, 101, //
    72, 92, 95, 98, 112, 100, 103, 99, //
];

/// Annex K.2 chrominance quantisation table, natural order.
pub(crate) const ANNEX_K_CHROMA: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, //
    18, 21, 26, 66, 99, 99, 99, 99, //
    24, 26, 56, 99, 99, 99, 99, 99, //
    47, 66, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
];

/// Scales `base` by the libjpeg quality curve: `scale = q < 50 ? 5000/q : 200 - 2*q`,
/// then `clamp((base * scale + 50) / 100, 1, 255)`. `quality` must be `1..=100`.
pub(crate) fn scaled_table(base: &[u16; 64], quality: u32) -> [u16; 64] {
    let scale = if quality < 50 {
        5000 / quality
    } else {
        200 - 2 * quality
    };
    let mut out = [0u16; 64];
    for (slot, &value) in out.iter_mut().zip(base.iter()) {
        let scaled = (u32::from(value) * scale + 50) / 100;
        *slot = scaled.clamp(1, 255) as u16;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zigzag_is_a_permutation_with_known_entries() {
        let mut seen = [false; 64];
        for &index in &ZIGZAG {
            assert!(index < 64);
            assert!(!seen[index], "duplicate zig-zag index {index}");
            seen[index] = true;
        }
        assert_eq!(ZIGZAG[0], 0);
        assert_eq!(ZIGZAG[1], 1);
        assert_eq!(ZIGZAG[2], 8);
        assert_eq!(ZIGZAG[3], 16);
        assert_eq!(ZIGZAG[5], 2);
        assert_eq!(ZIGZAG[63], 63);
    }

    #[test]
    fn annex_k_tables_are_the_documented_ones() {
        assert_eq!(ANNEX_K_LUMA[0], 16);
        assert_eq!(ANNEX_K_LUMA[63], 99);
        assert_eq!(ANNEX_K_CHROMA[0], 17);
        assert_eq!(ANNEX_K_CHROMA[63], 99);
    }

    #[test]
    fn quality_scaling_matches_the_libjpeg_curve() {
        // scale 100 at q=50: 16*100/100 = 16.
        assert_eq!(scaled_table(&ANNEX_K_LUMA, 50)[0], 16);
        // q=90: scale 20, (16*20 + 50) / 100 = 3.
        assert_eq!(scaled_table(&ANNEX_K_LUMA, 90)[0], 3);
        assert_eq!(scaled_table(&ANNEX_K_CHROMA, 90)[0], 3);
        // q=100: scale 0, clamped to 1.
        assert_eq!(scaled_table(&ANNEX_K_LUMA, 100)[0], 1);
        // q=1: scale 5000, clamped to 255.
        assert_eq!(scaled_table(&ANNEX_K_LUMA, 1)[0], 255);
    }

    #[test]
    fn quality_scaling_stays_in_range() {
        for quality in [1u32, 25, 50, 75, 90, 100] {
            let table = scaled_table(&ANNEX_K_LUMA, quality);
            assert!(table.iter().all(|&value| (1..=255).contains(&value)));
        }
    }
}
