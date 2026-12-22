//! The inverse MDCT, and the overlap-add of its blocks, as Vorbis, AAC and Opus
//! use them.

use std::f64::consts::PI;

#[derive(Clone, Copy, Default)]
struct Complex {
    re: f32,
    im: f32,
}

impl Complex {
    // Always inlined: debug builds run the oracle and sweep tests.
    #[inline(always)]
    fn mul(self, o: Complex) -> Complex {
        Complex {
            re: self.re * o.re - self.im * o.im,
            im: self.re * o.im + self.im * o.re,
        }
    }
}

/// `e^(-i angle)`, computed in f64.
fn twiddle(angle: f64) -> Complex {
    Complex {
        re: angle.cos() as f32,
        im: -angle.sin() as f32,
    }
}

/// The inverse MDCT of blocks of `n` samples, without scaling:
/// `y[i] = sum_k X[k] cos(2 pi / n (i + 1/2 + n/4)(k + 1/2))` for `i < n`,
/// `k < n/2`. It is a DCT-IV of size n/2, unfolded by symmetry, and that
/// DCT-IV is one complex FFT of size n/4 between two twiddle passes.
pub struct Imdct {
    n: usize,
    /// `e^(-i pi k / (n/2))`, k < n/4.
    pre: Vec<Complex>,
    /// `e^(-i pi (k + 1/4) / (n/2))`, k < n/4.
    post: Vec<Complex>,
    /// `e^(-2 pi i k / (n/4))`: the FFT's roots, k < n/8, or all of them when
    /// `odd` is not 1.
    roots: Vec<Complex>,
    /// Where the FFT takes each value: with `n/4` = `odd` 2^b, the b bits that
    /// say which group of `odd` values, reversed.
    reverse: Vec<usize>,
    /// 1 or 15.
    odd: usize,
    /// Scratch: the FFT data and the DCT-IV output.
    z: Vec<Complex>,
    dct: Vec<f32>,
}

impl Imdct {
    /// The tables for blocks of `n` samples. `n` is a power of two of at least 64,
    /// or 15 times one of at least 8.
    pub fn new(n: usize) -> Self {
        let m = (n / 2) as f64;
        let q = n / 4;
        let bits = q.trailing_zeros();
        let odd = q >> bits;
        Imdct {
            n,
            pre: (0..q).map(|k| twiddle(PI * k as f64 / m)).collect(),
            post: (0..q)
                .map(|k| twiddle(PI * (k as f64 + 0.25) / m))
                .collect(),
            roots: (0..if odd == 1 { q / 2 } else { q })
                .map(|k| twiddle(2.0 * PI * k as f64 / q as f64))
                .collect(),
            reverse: (0..q)
                .map(|k| {
                    let (group, place) = (k % (1 << bits), k >> bits);
                    (group.reverse_bits() >> (usize::BITS - bits)) * odd + place
                })
                .collect(),
            odd,
            z: vec![Complex::default(); q],
            dct: vec![0.0; n / 2],
        }
    }

    /// `spectrum` holds n/2 coefficients; `out` gets n samples.
    pub fn inverse(&mut self, spectrum: &[f32], out: &mut [f32]) {
        let (n, m, q) = (self.n, self.n / 2, self.n / 4);
        let z = &mut self.z;
        for k in 0..q {
            let t = Complex {
                re: spectrum[2 * k],
                im: spectrum[m - 1 - 2 * k],
            };
            z[self.reverse[k]] = t.mul(self.pre[k]);
        }
        if self.odd > 1 {
            // The plain sum: a small part of the work at this size.
            let mut group = [Complex::default(); 15];
            for values in z.chunks_exact_mut(self.odd) {
                group.copy_from_slice(values);
                for (k, value) in values.iter_mut().enumerate() {
                    let mut sum = Complex::default();
                    for (i, v) in group.iter().enumerate() {
                        let t = v.mul(self.roots[i * k % self.odd * (q / self.odd)]);
                        sum.re += t.re;
                        sum.im += t.im;
                    }
                    *value = sum;
                }
            }
        }
        let mut size = 2 * self.odd;
        while size <= q {
            let half = size / 2;
            let step = q / size;
            for group in z.chunks_exact_mut(size) {
                let (low, high) = group.split_at_mut(half);
                for (k, (a, b)) in low.iter_mut().zip(high.iter_mut()).enumerate() {
                    let t = b.mul(self.roots[k * step]);
                    let x = *a;
                    *a = Complex {
                        re: x.re + t.re,
                        im: x.im + t.im,
                    };
                    *b = Complex {
                        re: x.re - t.re,
                        im: x.im - t.im,
                    };
                }
            }
            size *= 2;
        }
        // The DCT-IV, Y, then unfolded into out[..n].
        let dct = &mut self.dct;
        for k in 0..q {
            let s = z[k].mul(self.post[k]);
            dct[2 * k] = s.re;
            dct[m - 1 - 2 * k] = -s.im;
        }
        // y[i] = Y[i + m/2], then -Y[3m/2 - 1 - i], then -Y[i - 3m/2].
        let (first, rest) = out[..n].split_at_mut(m / 2);
        let (middle, last) = rest.split_at_mut(m);
        first.copy_from_slice(&dct[m / 2..]);
        for (y, &d) in middle.iter_mut().zip(dct.iter().rev()) {
            *y = -d;
        }
        for (y, &d) in last.iter_mut().zip(&dct[..m / 2]) {
            *y = -d;
        }
    }
}

/// Writes the `previous.len() / 2 + current.len() / 2` samples between the
/// centres of two blocks: `previous` is the earlier block's right half
/// (n_prev / 2 samples), `current` the new block's left half (n / 2) and
/// `slope` the rising slope for `min(n_prev, n) / 2` samples.
pub fn overlap(previous: &[f32], current: &[f32], slope: &[f32], out: &mut [f32]) {
    let half = slope.len();
    // Where the overlap starts in each half: past the flat part of the larger
    // block's window.
    let a = previous.len() / 2 - half / 2;
    let b = current.len() / 2 - half / 2;
    out[..a].copy_from_slice(&previous[..a]);
    for i in 0..half {
        out[a + i] = previous[a + i] * slope[half - 1 - i] + current[b + i] * slope[i];
    }
    let start = b + half;
    out[a + half..a + half + b].copy_from_slice(&current[start..]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_direct_formula() {
        for n in [64, 256, 2048, 240, 480, 960, 1920] {
            let mut seed = 0x1234_5678u32;
            let spectrum: Vec<f32> = (0..n / 2)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 8) as f32 / (1 << 24) as f32 - 0.5
                })
                .collect();
            let mut fast = vec![0.0; n];
            Imdct::new(n).inverse(&spectrum, &mut fast);
            let mut worst = 0.0f64;
            for (i, &got) in fast.iter().enumerate() {
                let want: f64 = spectrum
                    .iter()
                    .enumerate()
                    .map(|(k, &x)| {
                        let phase = 2.0 * PI / n as f64
                            * (i as f64 + 0.5 + n as f64 / 4.0)
                            * (k as f64 + 0.5);
                        f64::from(x) * phase.cos()
                    })
                    .sum();
                worst = worst.max((f64::from(got) - want).abs());
            }
            assert!(worst < 1e-4 * (n as f64).sqrt(), "n = {n}: off by {worst}");
        }
    }

    #[test]
    fn overlap_places_the_slope_between_unequal_blocks() {
        let w = [0.2f32, 0.5, 0.8, 0.9];
        // Long (16) then short (8): 4 + 2 samples, the first 2 flat.
        let previous = [1.0f32; 8];
        let current = [2.0f32; 4];
        let mut out = [0.0f32; 6];
        overlap(&previous, &current, &w, &mut out);
        assert_eq!(out[..2], [1.0, 1.0]);
        for i in 0..4 {
            assert_eq!(out[2 + i], w[3 - i] + 2.0 * w[i]);
        }
        // Short then long: the slope first, then the long block's flat part.
        let previous = [1.0f32; 4];
        let current = [2.0f32; 8];
        overlap(&previous, &current, &w, &mut out);
        for i in 0..4 {
            assert_eq!(out[i], w[3 - i] + 2.0 * w[i]);
        }
        assert_eq!(out[4..], [2.0, 2.0]);
    }
}
