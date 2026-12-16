//! Polyphase synthesis filterbank (ISO/IEC 11172-3 2.4.3.2.2, figure A.2).

use std::f64::consts::PI;
use std::sync::OnceLock;

/// The first 257 coefficients `D[i]` of the synthesis window (table B.3),
/// in units of 2^-16, which the standard's values are exactly. The rest
/// follow by symmetry: `D[512 - i] = -D[i]`, except at multiples of 64
/// where the sign stays.
#[rustfmt::skip]
const WINDOW: [i32; 257] = [
         0,     -1,     -1,     -1,     -1,     -1,     -1,     -2,
        -2,     -2,     -2,     -3,     -3,     -4,     -4,     -5,
        -5,     -6,     -7,     -7,     -8,     -9,    -10,    -11,
       -13,    -14,    -16,    -17,    -19,    -21,    -24,    -26,
       -29,    -31,    -35,    -38,    -41,    -45,    -49,    -53,
       -58,    -63,    -68,    -73,    -79,    -85,    -91,    -97,
      -104,   -111,   -117,   -125,   -132,   -139,   -147,   -154,
      -161,   -169,   -176,   -183,   -190,   -196,   -202,   -208,
       213,    218,    222,    225,    227,    228,    228,    227,
       224,    221,    215,    208,    200,    189,    177,    163,
       146,    127,    106,     83,     57,     29,     -2,    -36,
       -72,   -111,   -153,   -197,   -244,   -294,   -347,   -401,
      -459,   -519,   -581,   -645,   -711,   -779,   -848,   -919,
      -991,  -1064,  -1137,  -1210,  -1283,  -1356,  -1428,  -1498,
     -1567,  -1634,  -1698,  -1759,  -1817,  -1870,  -1919,  -1962,
     -2001,  -2032,  -2057,  -2075,  -2085,  -2087,  -2080,  -2063,
      2037,   2000,   1952,   1893,   1822,   1739,   1644,   1535,
      1414,   1280,   1131,    970,    794,    605,    402,    185,
       -45,   -288,   -545,   -814,  -1095,  -1388,  -1692,  -2006,
     -2330,  -2663,  -3004,  -3351,  -3705,  -4063,  -4425,  -4788,
     -5153,  -5517,  -5879,  -6237,  -6589,  -6935,  -7271,  -7597,
     -7910,  -8209,  -8491,  -8755,  -8998,  -9219,  -9416,  -9585,
     -9727,  -9838,  -9916,  -9959,  -9966,  -9935,  -9863,  -9750,
     -9592,  -9389,  -9139,  -8840,  -8492,  -8092,  -7640,  -7134,
      6574,   5959,   5288,   4561,   3776,   2935,   2037,   1082,
        70,   -998,  -2122,  -3300,  -4533,  -5818,  -7154,  -8540,
     -9975, -11455, -12980, -14548, -16155, -17799, -19478, -21189,
    -22929, -24694, -26482, -28289, -30112, -31947, -33791, -35640,
    -37489, -39336, -41176, -43006, -44821, -46617, -48390, -50137,
    -51853, -53534, -55178, -56778, -58333, -59838, -61289, -62684,
    -64019, -65290, -66494, -67629, -68692, -69679, -70590, -71420,
    -72169, -72835, -73415, -73908, -74313, -74630, -74856, -74992,
     75038,
];

struct Tables {
    /// The full 512-coefficient window.
    window: [f32; 512],
    /// `cos(pi m (2k + 1) / 64)` for m in 0..32, k in 0..16: the 32-point
    /// DCT-II folded once, since row m of `x[31 - k]` is `(-1)^m` times
    /// that of `x[k]`.
    dct: [[f32; 16]; 32],
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut window = [0.0f32; 512];
        for (i, &d) in WINDOW.iter().enumerate() {
            let v = d as f32 / 65536.0;
            window[i] = v;
            if i > 0 {
                window[512 - i] = if i % 64 == 0 { v } else { -v };
            }
        }
        let mut dct = [[0.0f32; 16]; 32];
        for (m, row) in dct.iter_mut().enumerate() {
            for (k, c) in row.iter_mut().enumerate() {
                *c = (PI * (m * (2 * k + 1)) as f64 / 64.0).cos() as f32;
            }
        }
        Tables { window, dct }
    })
}

/// The synthesis window `D[i]`, full scale 1.0. The analysis window of the
/// encoder is `C[i] = D[i] / 32` (ISO/IEC 11172-3 tables C.1 and B.3).
pub(crate) fn window() -> &'static [f32; 512] {
    &tables().window
}

/// DCT-II in place, `X[m] = sum_k x[k] cos(pi m (2k + 1) / 64)`: even rows
/// from `x[k] + x[31 - k]`, odd rows from `x[k] - x[31 - k]`. Plain loops
/// rather than a recursive fast DCT: the tests run in debug builds, where
/// calls and iterator steps cost far more than the multiplies they save.
fn dct(x: &mut [f32; 32], table: &[[f32; 16]; 32]) {
    let mut folded = [[0.0f32; 16]; 2];
    let mut k = 0;
    while k < 16 {
        folded[0][k] = x[k] + x[31 - k];
        folded[1][k] = x[k] - x[31 - k];
        k += 1;
    }
    let mut m = 0;
    while m < 32 {
        let (row, input) = (&table[m], &folded[m & 1]);
        let (mut sum, mut k) = (0.0f32, 0);
        while k < 16 {
            sum += input[k] * row[k];
            k += 1;
        }
        x[m] = sum;
        m += 1;
    }
}

/// Per-channel state: the 1024-value `V` vector as a ring, stored twice
/// over so every window tap reads one contiguous run.
#[derive(Debug, Clone)]
pub(crate) struct Synth {
    v: [f32; 2048],
    offset: usize,
}

impl Default for Synth {
    fn default() -> Self {
        Synth {
            v: [0.0; 2048],
            offset: 0,
        }
    }
}

impl Synth {
    /// 32 PCM samples (full scale 1.0) from one time slot of 32 subband
    /// samples.
    pub fn run(&mut self, subbands: &[f32; 32], out: &mut [f32; 32]) {
        let t = tables();
        let mut x = *subbands;
        dct(&mut x, &t.dct);
        // V[i] = sum_k cos((16 + i)(2k + 1) pi / 64) S[k] from X, the DCT:
        // X[16 + i] below 16, 0 at 16, -X[48 - i] up to 47, then -X[i - 48].
        self.offset = (self.offset + 1024 - 64) & 1023;
        let base = self.offset;
        for i in 0..64 {
            let value = match i {
                0..=15 => x[16 + i],
                16 => 0.0,
                17..=47 => -x[48 - i],
                _ => -x[i - 48],
            };
            self.v[base + i] = value;
            self.v[(base + i + 1024) & 2047] = value;
        }
        *out = [0.0; 32];
        let mut i = 0;
        while i < 8 {
            let w = &t.window[64 * i..64 * i + 64];
            let v = &self.v[base + 128 * i..base + 128 * i + 128];
            let mut j = 0;
            while j < 32 {
                out[j] += w[j] * v[j] + w[32 + j] * v[96 + j];
                j += 1;
            }
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_dct_matches_the_definition() {
        let input: Vec<f32> = (0..32)
            .map(|k| ((k * 13 % 17) as f32 - 8.0) / 5.0)
            .collect();
        let mut x: [f32; 32] = input.clone().try_into().unwrap();
        dct(&mut x, &tables().dct);
        for (m, &got) in x.iter().enumerate() {
            let want: f64 = input
                .iter()
                .enumerate()
                .map(|(k, &v)| f64::from(v) * (PI * (m * (2 * k + 1)) as f64 / 64.0).cos())
                .sum();
            assert!((f64::from(got) - want).abs() < 1e-4, "{m}: {got} vs {want}");
        }
    }

    /// The matrixing from its definition, against the DCT shortcut.
    #[test]
    fn synthesis_matches_the_standard_matrixing() {
        let subbands: [f32; 32] = std::array::from_fn(|k| ((k * 11 % 13) as f32 - 6.0) / 7.0);
        let mut v = vec![0.0f64; 1024];
        let mut synth = Synth::default();
        let window = &tables().window;
        for _ in 0..20 {
            let mut out = [0.0; 32];
            synth.run(&subbands, &mut out);
            v.rotate_right(64);
            for (i, slot) in v.iter_mut().take(64).enumerate() {
                *slot = (0..32)
                    .map(|k| {
                        f64::from(subbands[k]) * (((16 + i) * (2 * k + 1)) as f64 * PI / 64.0).cos()
                    })
                    .sum();
            }
            for (j, &got) in out.iter().enumerate() {
                let want: f64 = (0..8)
                    .map(|i| {
                        f64::from(window[64 * i + j]) * v[128 * i + j]
                            + f64::from(window[64 * i + 32 + j]) * v[128 * i + 96 + j]
                    })
                    .sum();
                assert!((f64::from(got) - want).abs() < 1e-4, "{j}: {got} vs {want}");
            }
        }
    }

    #[test]
    fn window_has_the_standard_shape() {
        let w = &tables().window;
        assert_eq!(w[0], 0.0);
        assert_eq!(w[256], 75038.0 / 65536.0);
        assert_eq!(w[511], 1.0 / 65536.0);
        assert_eq!(w[448], w[64]);
    }
}
