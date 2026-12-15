//! Inverse transforms, RFC 6386 section 14.3 and 14.4.

/// Inverse Walsh-Hadamard transform of the Y2 block; returns the 16 luma DC values.
/// Inputs are dequantised tokens (at most 2114 * 440 in magnitude), so `i32` cannot overflow.
pub(crate) fn inverse_wht(input: &[i32; 16]) -> [i32; 16] {
    let mut tmp = [0i32; 16];
    for i in 0..4 {
        let a1 = input[i] + input[12 + i];
        let b1 = input[4 + i] + input[8 + i];
        let c1 = input[4 + i] - input[8 + i];
        let d1 = input[i] - input[12 + i];
        tmp[i] = a1 + b1;
        tmp[4 + i] = c1 + d1;
        tmp[8 + i] = a1 - b1;
        tmp[12 + i] = d1 - c1;
    }
    let mut out = [0i32; 16];
    for (row, out) in tmp
        .as_chunks::<4>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<4>().0)
    {
        let a1 = row[0] + row[3];
        let b1 = row[1] + row[2];
        let c1 = row[1] - row[2];
        let d1 = row[0] - row[3];
        out[0] = (a1 + b1 + 3) >> 3;
        out[1] = (c1 + d1 + 3) >> 3;
        out[2] = (a1 - b1 + 3) >> 3;
        out[3] = (d1 - c1 + 3) >> 3;
    }
    out
}

/// Inverse DCT of `coeffs`, added with clamping to the 4x4 block at `pos` in `buf`.
/// Arithmetic is `i64`: hostile coefficients would overflow the `i32` products.
pub(crate) fn idct_add(coeffs: &[i32; 16], buf: &mut [u8], pos: usize, stride: usize) {
    // x * sqrt(2) * cos(pi/8) and x * sqrt(2) * sin(pi/8) in 16-bit fixed point.
    fn mul1(x: i64) -> i64 {
        x + ((x * 20091) >> 16)
    }
    fn mul2(x: i64) -> i64 {
        (x * 35468) >> 16
    }

    let mut tmp = [0i64; 16];
    for i in 0..4 {
        let [c0, c1, c2, c3] = [0, 4, 8, 12].map(|row| i64::from(coeffs[row + i]));
        let a = c0 + c2;
        let b = c0 - c2;
        let c = mul2(c1) - mul1(c3);
        let d = mul1(c1) + mul2(c3);
        tmp[i] = a + d;
        tmp[4 + i] = b + c;
        tmp[8 + i] = b - c;
        tmp[12 + i] = a - d;
    }
    for (y, row) in tmp.as_chunks::<4>().0.iter().enumerate() {
        let a = row[0] + row[2];
        let b = row[0] - row[2];
        let c = mul2(row[1]) - mul1(row[3]);
        let d = mul1(row[1]) + mul2(row[3]);
        let residual = [a + d, b + c, b - c, a - d];
        let start = pos + y * stride;
        if let Some(pixels) = buf.get_mut(start..start + 4) {
            for (pixel, r) in pixels.iter_mut().zip(residual) {
                *pixel = (i64::from(*pixel) + ((r + 4) >> 3)).clamp(0, 255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block_after_idct(coeffs: &[i32; 16], fill: u8) -> [u8; 16] {
        let mut buf = [fill; 16];
        idct_add(coeffs, &mut buf, 0, 4);
        buf
    }

    #[test]
    fn dc_only_idct_adds_rounded_eighth() {
        let mut coeffs = [0; 16];
        coeffs[0] = 100; // (100 + 4) >> 3 = 13
        assert_eq!(block_after_idct(&coeffs, 50), [63; 16]);
        coeffs[0] = -100; // (-100 + 4) >> 3 = -12
        assert_eq!(block_after_idct(&coeffs, 50), [38; 16]);
    }

    #[test]
    fn first_horizontal_ac_matches_hand_computed_rfc_result() {
        // Vertical pass spreads 100 down column 1; horizontal pass gives
        // c1 = 100 * 35468 >> 16 = 54 and d1 = 100 + (100 * 20091 >> 16) = 130.
        let mut coeffs = [0; 16];
        coeffs[1] = 100;
        let row = [144, 135, 121, 112];
        let expected: Vec<u8> = row.iter().cycle().take(16).copied().collect();
        assert_eq!(block_after_idct(&coeffs, 128).to_vec(), expected);
    }

    #[test]
    fn idct_clamps_to_pixel_range() {
        let mut coeffs = [0; 16];
        coeffs[0] = 4000;
        assert_eq!(block_after_idct(&coeffs, 200), [255; 16]);
        coeffs[0] = -4000;
        assert_eq!(block_after_idct(&coeffs, 20), [0; 16]);
    }

    #[test]
    fn idct_writes_inside_a_strided_buffer() {
        let mut buf = [7u8; 6 * 6];
        let mut coeffs = [0; 16];
        coeffs[0] = 8; // +1 everywhere
        idct_add(&coeffs, &mut buf, 6 + 1, 6);
        for y in 0..6 {
            for x in 0..6 {
                let inside = (1..5).contains(&x) && (1..5).contains(&y);
                assert_eq!(buf[y * 6 + x], if inside { 8 } else { 7 }, "({x},{y})");
            }
        }
    }

    #[test]
    fn idct_survives_extreme_coefficients() {
        let coeffs = [
            i32::MAX / 2,
            i32::MIN / 2,
            930_160,
            -930_160,
            1,
            2,
            3,
            4,
            5,
            6,
            7,
            8,
            9,
            10,
            11,
            12,
        ];
        block_after_idct(&coeffs, 128);
    }

    #[test]
    fn wht_dc_only_spreads_rounded_eighth() {
        let mut input = [0; 16];
        input[0] = 85; // (85 + 3) >> 3 = 11
        assert_eq!(inverse_wht(&input), [11; 16]);
    }

    #[test]
    fn wht_first_ac_matches_hand_computed_rfc_result() {
        let mut input = [0; 16];
        input[1] = 80;
        let row = [10, 10, -10, -10];
        let expected: Vec<i32> = row.iter().cycle().take(16).copied().collect();
        assert_eq!(inverse_wht(&input).to_vec(), expected);
    }
}
