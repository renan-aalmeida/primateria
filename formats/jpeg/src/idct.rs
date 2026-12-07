//! Integer inverse DCT, ported from libjpeg-turbo's `jidctint.c`
//! (`jpeg_idct_islow`).
//!
//! This file is derived from the Independent JPEG Group's `jidctint.c`.
//! The IJG notice applies to the constants and algorithm below:
//!
//! ```text
//! Copyright (C) 1994-1996, Thomas G. Lane.
//! This file is part of the Independent JPEG Group's software.
//! For conditions of distribution and use, see the accompanying README file.
//! ```
//!
//! The algorithm is the Loeffler/Ligtenberg/Moschytz integer IDCT with
//! `CONST_BITS = 13` and `PASS1_BITS = 2`. Dequantised coefficients are
//! clamped to a wide safe range before the transform so hostile input can
//! never overflow the accumulators.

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

/// Guards the accumulators against hostile coefficients; well outside the
/// range of any valid 8-bit baseline block.
const DEQUANT_LIMIT: i64 = 1 << 20;

fn descale(value: i64, shift: u32) -> i64 {
    (value + (1i64 << (shift - 1))) >> shift
}

fn clamp_sample(value: i64) -> u8 {
    (value + 128).clamp(0, 255) as u8
}

fn dequant(coef: i32, quant: u16) -> i64 {
    (i64::from(coef) * i64::from(quant)).clamp(-DEQUANT_LIMIT, DEQUANT_LIMIT)
}

/// Transforms one 8x8 block of dequantised coefficients into `0..=255` samples.
pub(crate) fn idct_islow(coeffs: &[i32; 64], quant: &[u16; 64], out: &mut [u8; 64]) {
    let mut workspace = [0i64; 64];
    let shift1 = CONST_BITS - PASS1_BITS;

    // Pass 1: columns.
    for column in 0..8 {
        if (1..8).all(|row| coeffs[row * 8 + column] == 0) {
            let dcval = dequant(coeffs[column], quant[column]) << PASS1_BITS;
            for row in 0..8 {
                workspace[row * 8 + column] = dcval;
            }
            continue;
        }

        let value = |row: usize| dequant(coeffs[row * 8 + column], quant[row * 8 + column]);

        let z2 = value(2);
        let z3 = value(6);
        let z1 = (z2 + z3) * FIX_0_541196100;
        let tmp2 = z1 + z3 * -FIX_1_847759065;
        let tmp3 = z1 + z2 * FIX_0_765366865;

        let z2 = value(0);
        let z3 = value(4);
        let tmp0 = (z2 + z3) << CONST_BITS;
        let tmp1 = (z2 - z3) << CONST_BITS;

        let tmp10 = tmp0 + tmp3;
        let tmp13 = tmp0 - tmp3;
        let tmp11 = tmp1 + tmp2;
        let tmp12 = tmp1 - tmp2;

        let mut a0 = value(7);
        let mut a1 = value(5);
        let mut a2 = value(3);
        let mut a3 = value(1);

        let z1 = a0 + a3;
        let z2 = a1 + a2;
        let z3 = a0 + a2;
        let z4 = a1 + a3;
        let z5 = (z3 + z4) * FIX_1_175875602;

        a0 *= FIX_0_298631336;
        a1 *= FIX_2_053119869;
        a2 *= FIX_3_072711026;
        a3 *= FIX_1_501321110;
        let z1 = z1 * -FIX_0_899976223;
        let z2 = z2 * -FIX_2_562915447;
        let z3 = z3 * -FIX_1_961570560 + z5;
        let z4 = z4 * -FIX_0_390180644 + z5;

        let a0 = a0 + z1 + z3;
        let a1 = a1 + z2 + z4;
        let a2 = a2 + z2 + z3;
        let a3 = a3 + z1 + z4;

        workspace[column] = descale(tmp10 + a3, shift1);
        workspace[7 * 8 + column] = descale(tmp10 - a3, shift1);
        workspace[8 + column] = descale(tmp11 + a2, shift1);
        workspace[6 * 8 + column] = descale(tmp11 - a2, shift1);
        workspace[2 * 8 + column] = descale(tmp12 + a1, shift1);
        workspace[5 * 8 + column] = descale(tmp12 - a1, shift1);
        workspace[3 * 8 + column] = descale(tmp13 + a0, shift1);
        workspace[4 * 8 + column] = descale(tmp13 - a0, shift1);
    }

    // Pass 2: rows.
    let shift2 = CONST_BITS + PASS1_BITS + 3;
    for row in 0..8 {
        let base = row * 8;
        if workspace[base + 1..base + 8]
            .iter()
            .all(|&value| value == 0)
        {
            let sample = clamp_sample(descale(workspace[base], PASS1_BITS + 3));
            for column in 0..8 {
                out[base + column] = sample;
            }
            continue;
        }

        let value = |column: usize| workspace[base + column];

        let z2 = value(2);
        let z3 = value(6);
        let z1 = (z2 + z3) * FIX_0_541196100;
        let tmp2 = z1 + z3 * -FIX_1_847759065;
        let tmp3 = z1 + z2 * FIX_0_765366865;

        let tmp0 = (value(0) + value(4)) << CONST_BITS;
        let tmp1 = (value(0) - value(4)) << CONST_BITS;

        let tmp10 = tmp0 + tmp3;
        let tmp13 = tmp0 - tmp3;
        let tmp11 = tmp1 + tmp2;
        let tmp12 = tmp1 - tmp2;

        let mut a0 = value(7);
        let mut a1 = value(5);
        let mut a2 = value(3);
        let mut a3 = value(1);

        let z1 = a0 + a3;
        let z2 = a1 + a2;
        let z3 = a0 + a2;
        let z4 = a1 + a3;
        let z5 = (z3 + z4) * FIX_1_175875602;

        a0 *= FIX_0_298631336;
        a1 *= FIX_2_053119869;
        a2 *= FIX_3_072711026;
        a3 *= FIX_1_501321110;
        let z1 = z1 * -FIX_0_899976223;
        let z2 = z2 * -FIX_2_562915447;
        let z3 = z3 * -FIX_1_961570560 + z5;
        let z4 = z4 * -FIX_0_390180644 + z5;

        let a0 = a0 + z1 + z3;
        let a1 = a1 + z2 + z4;
        let a2 = a2 + z2 + z3;
        let a3 = a3 + z1 + z4;

        out[base] = clamp_sample(descale(tmp10 + a3, shift2));
        out[base + 7] = clamp_sample(descale(tmp10 - a3, shift2));
        out[base + 1] = clamp_sample(descale(tmp11 + a2, shift2));
        out[base + 6] = clamp_sample(descale(tmp11 - a2, shift2));
        out[base + 2] = clamp_sample(descale(tmp12 + a1, shift2));
        out[base + 5] = clamp_sample(descale(tmp12 - a1, shift2));
        out[base + 3] = clamp_sample(descale(tmp13 + a0, shift2));
        out[base + 4] = clamp_sample(descale(tmp13 - a0, shift2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit_quant() -> [u16; 64] {
        [1; 64]
    }

    #[test]
    fn dc_only_is_flat() {
        let quant = unit_quant();
        let mut coeffs = [0i32; 64];
        coeffs[0] = 0;
        let mut out = [0u8; 64];
        idct_islow(&coeffs, &quant, &mut out);
        assert!(out.iter().all(|&sample| sample == 128));

        coeffs[0] = 80; // 80 / 8 = 10
        idct_islow(&coeffs, &quant, &mut out);
        assert!(out.iter().all(|&sample| sample == 138));
    }

    fn reference_idct(coeffs: &[i32; 64], quant: &[u16; 64]) -> [f64; 64] {
        let mut out = [0f64; 64];
        for y in 0..8 {
            for x in 0..8 {
                let mut sum = 0f64;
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
                        let d = f64::from(coeffs[v * 8 + u]) * f64::from(quant[v * 8 + u]);
                        let cos_u =
                            (((2 * x + 1) as f64) * u as f64 * std::f64::consts::PI / 16.0).cos();
                        let cos_v =
                            (((2 * y + 1) as f64) * v as f64 * std::f64::consts::PI / 16.0).cos();
                        sum += cu * cv * d * cos_u * cos_v;
                    }
                }
                out[y * 8 + x] = sum / 4.0;
            }
        }
        out
    }

    fn assert_close(coeffs: &[i32; 64], quant: &[u16; 64]) {
        let mut out = [0u8; 64];
        idct_islow(coeffs, quant, &mut out);
        let reference = reference_idct(coeffs, quant);
        for (index, &sample) in out.iter().enumerate() {
            let expected = (reference[index] + 128.0).round().clamp(0.0, 255.0) as i32;
            let diff = i32::from(sample) - expected;
            assert!(
                diff.abs() <= 1,
                "index {index}: integer {sample}, float {expected} (diff {diff})"
            );
        }
    }

    #[test]
    fn impulse_matches_the_float_reference() {
        let quant = unit_quant();
        let mut coeffs = [0i32; 64];
        coeffs[1] = 64;
        assert_close(&coeffs, &quant);
        coeffs.fill(0);
        coeffs[9] = -40;
        assert_close(&coeffs, &quant);
    }

    #[test]
    fn random_blocks_match_the_float_reference() {
        let mut state = 0x9e37_79b9u32;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state
        };
        for _ in 0..64 {
            let mut coeffs = [0i32; 64];
            let mut quant = [0u16; 64];
            for index in 0..64 {
                coeffs[index] = (next() % 129) as i32 - 64;
                quant[index] = (next() % 8 + 1) as u16;
            }
            assert_close(&coeffs, &quant);
        }
    }

    #[test]
    fn hostile_coefficients_do_not_panic() {
        let coeffs = [i32::MAX; 64];
        let quant = [u16::MAX; 64];
        let mut out = [0u8; 64];
        idct_islow(&coeffs, &quant, &mut out);
        let coeffs = [i32::MIN; 64];
        idct_islow(&coeffs, &quant, &mut out);
    }
}
