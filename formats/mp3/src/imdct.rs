//! Hybrid filterbank: IMDCT, windowing, overlap-add and frequency inversion
//! (ISO/IEC 11172-3 2.4.3.4.10.2).

use std::f64::consts::PI;
use std::sync::OnceLock;

use crate::sideinfo::Granule;

struct Tables {
    /// `cos(pi / 72 * (2i + 19) * (2k + 1))` for the 18 outputs `i` in
    /// 0..9 and 18..27; the other 18 follow by symmetry.
    long: [[f32; 18]; 18],
    /// `cos(pi / 24 * (2i + 7) * (2k + 1))`, i in 0..12, k in 0..6.
    short: [[f32; 6]; 12],
    /// Windows for block types 0, 1 and 3 (2 is unused here).
    window: [[f32; 36]; 4],
    short_window: [f32; 12],
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut t = Tables {
            long: [[0.0; 18]; 18],
            short: [[0.0; 6]; 12],
            window: [[0.0; 36]; 4],
            short_window: [0.0; 12],
        };
        for (row, out) in t.long.iter_mut().enumerate() {
            let i = if row < 9 { row } else { row + 9 } as f64;
            for (k, c) in out.iter_mut().enumerate() {
                *c = (PI / 72.0 * (2.0 * i + 19.0) * (2.0 * k as f64 + 1.0)).cos() as f32;
            }
        }
        for (i, out) in t.short.iter_mut().enumerate() {
            for (k, c) in out.iter_mut().enumerate() {
                *c = (PI / 24.0 * (2.0 * i as f64 + 7.0) * (2.0 * k as f64 + 1.0)).cos() as f32;
            }
        }
        let sine36 = |i: usize| (PI / 36.0 * (i as f64 + 0.5)).sin();
        let sine12 = |i: usize| (PI / 12.0 * (i as f64 + 0.5)).sin();
        for i in 0..36 {
            t.window[0][i] = sine36(i) as f32;
            t.window[1][i] = match i {
                0..=17 => sine36(i),
                18..=23 => 1.0,
                24..=29 => sine12(i - 18),
                _ => 0.0,
            } as f32;
            t.window[3][i] = match i {
                0..=5 => 0.0,
                6..=11 => sine12(i - 6),
                12..=17 => 1.0,
                _ => sine36(i),
            } as f32;
        }
        for i in 0..12 {
            t.short_window[i] = sine12(i) as f32;
        }
        t
    })
}

/// 36 windowed outputs of the long IMDCT of 18 lines.
///
/// The hot loops index plainly: the tests run in debug builds, where every
/// iterator step is a call.
fn long_block(input: &[f32], window: &[f32; 36], out: &mut [f32; 36]) {
    let t = tables();
    let mut half = [0.0f32; 18];
    let mut row = 0;
    while row < 18 {
        let (c, mut acc, mut k) = (&t.long[row], 0.0f32, 0);
        while k < 18 {
            acc += input[k] * c[k];
            k += 1;
        }
        half[row] = acc;
        row += 1;
    }
    for i in 0..9 {
        out[i] = half[i];
        out[17 - i] = -half[i];
        out[18 + i] = half[9 + i];
        out[35 - i] = half[9 + i];
    }
    for (o, w) in out.iter_mut().zip(window) {
        *o *= w;
    }
}

/// The three overlapped, windowed 12-point IMDCTs of a short-block
/// subband, placed at 6, 12 and 18 within 36 outputs.
fn short_block(input: &[f32], out: &mut [f32; 36]) {
    let t = tables();
    *out = [0.0; 36];
    for w in 0..3 {
        for i in 0..12 {
            let (c, mut sum, mut k) = (&t.short[i], 0.0f32, 0);
            while k < 6 {
                sum += input[3 * k + w] * c[k];
                k += 1;
            }
            out[6 + 6 * w + i] += sum * t.short_window[i];
        }
    }
}

/// Per-channel state: the second half of the previous granule's IMDCT.
#[derive(Debug, Clone)]
pub(crate) struct Imdct {
    overlap: [[f32; 18]; 32],
}

impl Default for Imdct {
    fn default() -> Self {
        Imdct {
            overlap: [[0.0; 18]; 32],
        }
    }
}

impl Imdct {
    /// Turns the 576 lines of a granule into 18 time slots of 32 subband
    /// samples, `out[slot][subband]`. As in ffmpeg, mixed blocks are long
    /// in subbands 0 and 1 (normal window) and short above.
    pub fn run(&mut self, xr: &[f32; 576], g: &Granule, out: &mut [[f32; 32]; 18]) {
        let t = tables();
        let mut block = [0.0f32; 36];
        for sb in 0..32 {
            let input = &xr[18 * sb..18 * sb + 18];
            let overlap = &mut self.overlap[sb];
            if input.iter().all(|&v| v == 0.0) {
                block = [0.0; 36];
            } else if g.block_type == 2 && !(g.mixed && sb < 2) {
                short_block(input, &mut block);
            } else {
                let kind = if g.block_type == 2 {
                    0
                } else {
                    usize::from(g.block_type & 3)
                };
                long_block(input, &t.window[kind], &mut block);
            }
            for i in 0..18 {
                let mut sample = block[i] + overlap[i];
                // Frequency inversion: odd samples of odd subbands.
                if sb & i & 1 == 1 {
                    sample = -sample;
                }
                out[i][sb] = sample;
                overlap[i] = block[18 + i];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The IMDCT straight from the standard's formula.
    fn reference(input: &[f32], n: usize) -> Vec<f64> {
        (0..n)
            .map(|i| {
                (0..n / 2)
                    .map(|k| {
                        f64::from(input[k])
                            * (PI / (2 * n) as f64
                                * (2 * i + 1 + n / 2) as f64
                                * (2 * k + 1) as f64)
                                .cos()
                    })
                    .sum()
            })
            .collect()
    }

    #[test]
    fn long_block_matches_the_formula() {
        let input: Vec<f32> = (0..18).map(|k| ((k * 7 % 11) as f32 - 5.0) / 3.0).collect();
        let mut out = [0.0; 36];
        let ones = [1.0; 36];
        long_block(&input, &ones, &mut out);
        for (i, want) in reference(&input, 36).into_iter().enumerate() {
            assert!(
                (f64::from(out[i]) - want).abs() < 1e-4,
                "{i}: {} vs {want}",
                out[i]
            );
        }
    }

    #[test]
    fn short_block_matches_the_formula_per_window() {
        let input: Vec<f32> = (0..18).map(|k| ((k * 5 % 7) as f32 - 3.0) / 2.0).collect();
        let mut out = [0.0; 36];
        short_block(&input, &mut out);
        let t = tables();
        let mut want = [0.0f64; 36];
        for w in 0..3 {
            let window: Vec<f32> = (0..6).map(|k| input[3 * k + w]).collect();
            for (i, v) in reference(&window, 12).into_iter().enumerate() {
                want[6 + 6 * w + i] += v * f64::from(t.short_window[i]);
            }
        }
        for i in 0..36 {
            assert!((f64::from(out[i]) - want[i]).abs() < 1e-4, "{i}");
        }
    }

    #[test]
    fn overlap_carries_into_the_next_granule() {
        let mut imdct = Imdct::default();
        let mut xr = [0.0; 576];
        xr[18 + 3] = 1.0; // subband 1
        let mut first = [[0.0; 32]; 18];
        imdct.run(&xr, &Granule::default(), &mut first);
        let mut second = [[0.0; 32]; 18];
        imdct.run(&[0.0; 576], &Granule::default(), &mut second);
        assert!(second.iter().any(|slot| slot[1] != 0.0));
        assert!(second.iter().all(|slot| slot[0] == 0.0 && slot[2] == 0.0));
        let mut third = [[0.0; 32]; 18];
        imdct.run(&[0.0; 576], &Granule::default(), &mut third);
        assert!(third.iter().flatten().all(|&v| v == 0.0));
    }
}
