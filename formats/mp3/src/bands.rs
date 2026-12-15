//! Scalefactor band tables: ISO/IEC 11172-3 table B.8 and ISO/IEC 13818-3
//! table B.2 (MPEG-2.5 uses the 13818-3 tables of half the rate, and its
//! own for 8 kHz). Rows follow `Header::rate_index`.

/// Long-block band widths, 22 bands of 576 lines.
#[rustfmt::skip]
pub(crate) const LONG_SIZES: [[u8; 22]; 9] = [
    [4, 4, 4, 4, 4, 4, 6, 6, 8, 8, 10, 12, 16, 20, 24, 28, 34, 42, 50, 54, 76, 158], // 44.1
    [4, 4, 4, 4, 4, 4, 6, 6, 6, 8, 10, 12, 16, 18, 22, 28, 34, 40, 46, 54, 54, 192], // 48
    [4, 4, 4, 4, 4, 4, 6, 6, 8, 10, 12, 16, 20, 24, 30, 38, 46, 56, 68, 84, 102, 26], // 32
    [6, 6, 6, 6, 6, 6, 8, 10, 12, 14, 16, 20, 24, 28, 32, 38, 46, 52, 60, 68, 58, 54], // 22.05
    [6, 6, 6, 6, 6, 6, 8, 10, 12, 14, 16, 18, 22, 26, 32, 38, 46, 54, 62, 70, 76, 36], // 24
    [6, 6, 6, 6, 6, 6, 8, 10, 12, 14, 16, 20, 24, 28, 32, 38, 46, 52, 60, 68, 58, 54], // 16
    [6, 6, 6, 6, 6, 6, 8, 10, 12, 14, 16, 20, 24, 28, 32, 38, 46, 52, 60, 68, 58, 54], // 11.025
    [6, 6, 6, 6, 6, 6, 8, 10, 12, 14, 16, 20, 24, 28, 32, 38, 46, 52, 60, 68, 58, 54], // 12
    [12, 12, 12, 12, 12, 12, 16, 20, 24, 28, 32, 40, 48, 56, 64, 76, 90, 2, 2, 2, 2, 2], // 8
];

/// Short-block band widths, 13 bands of 192 lines per window.
#[rustfmt::skip]
pub(crate) const SHORT_SIZES: [[u8; 13]; 9] = [
    [4, 4, 4, 4, 6, 8, 10, 12, 14, 18, 22, 30, 56], // 44.1
    [4, 4, 4, 4, 6, 6, 10, 12, 14, 16, 20, 26, 66], // 48
    [4, 4, 4, 4, 6, 8, 12, 16, 20, 26, 34, 42, 12], // 32
    [4, 4, 4, 6, 6, 8, 10, 14, 18, 26, 32, 42, 18], // 22.05
    [4, 4, 4, 6, 8, 10, 12, 14, 18, 24, 32, 44, 12], // 24
    [4, 4, 4, 6, 8, 10, 12, 14, 18, 24, 30, 40, 18], // 16
    [4, 4, 4, 6, 8, 10, 12, 14, 18, 24, 30, 40, 18], // 11.025
    [4, 4, 4, 6, 8, 10, 12, 14, 18, 24, 30, 40, 18], // 12
    [8, 8, 8, 12, 16, 20, 24, 28, 36, 2, 2, 2, 26], // 8
];

/// Long-block pre-emphasis (table B.6), added to the scalefactors when
/// `preflag` is set.
pub(crate) const PRETAB: [u8; 22] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2, 0,
];

const fn starts<const N: usize, const M: usize>(sizes: &[[u8; N]; 9]) -> [[u16; M]; 9] {
    let mut out = [[0; M]; 9];
    let mut rate = 0;
    while rate < 9 {
        let mut band = 0;
        while band < N {
            out[rate][band + 1] = out[rate][band] + sizes[rate][band] as u16;
            band += 1;
        }
        rate += 1;
    }
    out
}

/// First line of each long band, and 576 at index 22.
pub(crate) const LONG_START: [[u16; 23]; 9] = starts(&LONG_SIZES);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_cover_every_line() {
        let short: [[u16; 14]; 9] = starts(&SHORT_SIZES);
        for rate in 0..9 {
            assert_eq!(LONG_START[rate][22], 576, "rate {rate}");
            assert_eq!(short[rate][13], 192, "rate {rate}");
        }
        // Spot checks against the standard's band index tables.
        assert_eq!(LONG_START[0][21], 418);
        assert_eq!(LONG_START[4][18], 332);
        assert_eq!(short[8][9], 160);
    }
}
