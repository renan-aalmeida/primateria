//! Integer forward DCT, ported from libjpeg-turbo's `jfdctint.c`
//! (`jpeg_fdct_islow`).
//!
//! This file is derived from the Independent JPEG Group's `jfdctint.c`.
//! The IJG notice applies to the constants and algorithm below:
//!
//! ```text
//! Copyright (C) 1994-1996, Thomas G. Lane.
//! This file is part of the Independent JPEG Group's software.
//! For conditions of distribution and use, see the accompanying README file.
//! ```
//!
//! Output is scaled by 8 relative to the normalised DCT, exactly like libjpeg;
//! the encoder divides by `8 * quantval` to compensate.

const CONST_BITS: u32 = 13;
const PASS1_BITS: u32 = 2;

const FIX_0_298631336: i64 = 2446;
const FIX_0_390180644: i64 = 3196;
const FIX_0_541196100: i64 = 4433;
const FIX_0_765366865: i64 = 6270;
const FIX_0_899976223: i64 = 7373;
const FIX_1_175875602: i64 = 9633;
const FIX_1_501321110: i64 = 12299;
const FIX_1_847759065: i64 = 15137;
const FIX_1_961570560: i64 = 16069;
const FIX_2_053119869: i64 = 16819;
const FIX_2_562915447: i64 = 20995;
const FIX_3_072711026: i64 = 25172;

fn descale(value: i64, shift: u32) -> i64 {
    (value + (1i64 << (shift - 1))) >> shift
}

/// Forward-transforms one 8x8 block of level-shifted samples (`-128..=127`).
/// The output is scaled by 8 (a constant block of `n` yields a DC term of `64*n`).
pub(crate) fn fdct_islow(input: &[i32; 64], out: &mut [i32; 64]) {
    let mut data = [0i64; 64];
    for (slot, &value) in data.iter_mut().zip(input.iter()) {
        *slot = i64::from(value);
    }

    let shift1 = CONST_BITS - PASS1_BITS;

    // Pass 1: rows.
    for row in 0..8 {
        let base = row * 8;
        let p = |column: usize| data[base + column];

        let tmp0 = p(0) + p(7);
        let tmp7 = p(0) - p(7);
        let tmp1 = p(1) + p(6);
        let tmp6 = p(1) - p(6);
        let tmp2 = p(2) + p(5);
        let tmp5 = p(2) - p(5);
        let tmp3 = p(3) + p(4);
        let tmp4 = p(3) - p(4);

        let tmp10 = tmp0 + tmp3;
        let tmp13 = tmp0 - tmp3;
        let tmp11 = tmp1 + tmp2;
        let tmp12 = tmp1 - tmp2;

        data[base] = (tmp10 + tmp11) << PASS1_BITS;
        data[base + 4] = (tmp10 - tmp11) << PASS1_BITS;

        let z1 = (tmp12 + tmp13) * FIX_0_541196100;
        data[base + 2] = descale(z1 + tmp13 * FIX_0_765366865, shift1);
        data[base + 6] = descale(z1 + tmp12 * -FIX_1_847759065, shift1);

        let z1 = tmp4 + tmp7;
        let z2 = tmp5 + tmp6;
        let z3 = tmp4 + tmp6;
        let z4 = tmp5 + tmp7;
        let z5 = (z3 + z4) * FIX_1_175875602;

        let tmp4 = tmp4 * FIX_0_298631336;
        let tmp5 = tmp5 * FIX_2_053119869;
        let tmp6 = tmp6 * FIX_3_072711026;
        let tmp7 = tmp7 * FIX_1_501321110;
        let z1 = z1 * -FIX_0_899976223;
        let z2 = z2 * -FIX_2_562915447;
        let z3 = z3 * -FIX_1_961570560 + z5;
        let z4 = z4 * -FIX_0_390180644 + z5;

        data[base + 7] = descale(tmp4 + z1 + z3, shift1);
        data[base + 5] = descale(tmp5 + z2 + z4, shift1);
        data[base + 3] = descale(tmp6 + z2 + z3, shift1);
        data[base + 1] = descale(tmp7 + z1 + z4, shift1);
    }

    // Pass 2: columns.
    let shift2 = CONST_BITS + PASS1_BITS;
    for column in 0..8 {
        let p = |row: usize| data[row * 8 + column];

        let tmp0 = p(0) + p(7);
        let tmp7 = p(0) - p(7);
        let tmp1 = p(1) + p(6);
        let tmp6 = p(1) - p(6);
        let tmp2 = p(2) + p(5);
        let tmp5 = p(2) - p(5);
        let tmp3 = p(3) + p(4);
        let tmp4 = p(3) - p(4);

        let tmp10 = tmp0 + tmp3;
        let tmp13 = tmp0 - tmp3;
        let tmp11 = tmp1 + tmp2;
        let tmp12 = tmp1 - tmp2;

        data[column] = descale(tmp10 + tmp11, PASS1_BITS);
        data[4 * 8 + column] = descale(tmp10 - tmp11, PASS1_BITS);

        let z1 = (tmp12 + tmp13) * FIX_0_541196100;
        data[2 * 8 + column] = descale(z1 + tmp13 * FIX_0_765366865, shift2);
        data[6 * 8 + column] = descale(z1 + tmp12 * -FIX_1_847759065, shift2);

        let z1 = tmp4 + tmp7;
        let z2 = tmp5 + tmp6;
        let z3 = tmp4 + tmp6;
        let z4 = tmp5 + tmp7;
        let z5 = (z3 + z4) * FIX_1_175875602;

        let tmp4 = tmp4 * FIX_0_298631336;
        let tmp5 = tmp5 * FIX_2_053119869;
        let tmp6 = tmp6 * FIX_3_072711026;
        let tmp7 = tmp7 * FIX_1_501321110;
        let z1 = z1 * -FIX_0_899976223;
        let z2 = z2 * -FIX_2_562915447;
        let z3 = z3 * -FIX_1_961570560 + z5;
        let z4 = z4 * -FIX_0_390180644 + z5;

        data[7 * 8 + column] = descale(tmp4 + z1 + z3, shift2);
        data[5 * 8 + column] = descale(tmp5 + z2 + z4, shift2);
        data[3 * 8 + column] = descale(tmp6 + z2 + z3, shift2);
        data[8 + column] = descale(tmp7 + z1 + z4, shift2);
    }

    for (slot, &value) in out.iter_mut().zip(data.iter()) {
        *slot = value as i32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_fdct(input: &[i32; 64]) -> [f64; 64] {
        let mut out = [0f64; 64];
        for v in 0..8 {
            for u in 0..8 {
                let cu = if u == 0 {
                    std::f64::consts::FRAC_1_SQRT_2
                } else {
                    1.0
                };
                let cv = if v == 0 {
                    std::f64::consts::FRAC_1_SQRT_2
                } else {
                    1.0
                };
                let mut sum = 0f64;
                for y in 0..8 {
                    for x in 0..8 {
                        let cos_u =
                            (((2 * x + 1) as f64) * u as f64 * std::f64::consts::PI / 16.0).cos();
                        let cos_v =
                            (((2 * y + 1) as f64) * v as f64 * std::f64::consts::PI / 16.0).cos();
                        sum += f64::from(input[y * 8 + x]) * cos_u * cos_v;
                    }
                }
                // jfdctint output is 8x the normalised DCT.
                out[v * 8 + u] = 8.0 * sum / 4.0 * cu * cv;
            }
        }
        out
    }

    #[test]
    fn constant_block_has_only_a_dc_term() {
        let mut input = [5i32; 64];
        input.iter_mut().for_each(|value| *value = 5);
        let mut out = [0i32; 64];
        fdct_islow(&input, &mut out);
        assert_eq!(out[0], 320);
        assert!(out[1..].iter().all(|&value| value == 0));
    }

    #[test]
    fn impulse_matches_the_float_reference() {
        let mut input = [0i32; 64];
        input[0] = -128;
        let mut out = [0i32; 64];
        fdct_islow(&input, &mut out);
        let reference = reference_fdct(&input);
        for (index, &value) in out.iter().enumerate() {
            let diff = (f64::from(value) - reference[index]).abs();
            assert!(
                diff <= 1.0,
                "index {index}: {value} vs {}",
                reference[index]
            );
        }
    }

    #[test]
    fn random_blocks_match_the_float_reference() {
        let mut state = 0x1234_5678u32;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state
        };
        for _ in 0..64 {
            let mut input = [0i32; 64];
            for value in input.iter_mut() {
                *value = (next() % 256) as i32 - 128;
            }
            let mut out = [0i32; 64];
            fdct_islow(&input, &mut out);
            let reference = reference_fdct(&input);
            for (index, &value) in out.iter().enumerate() {
                let diff = (f64::from(value) - reference[index]).abs();
                assert!(
                    diff <= 1.0,
                    "index {index}: {value} vs {} (diff {diff})",
                    reference[index]
                );
            }
        }
    }
}
