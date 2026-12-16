//! Forward hybrid filterbank, the encoder's mirror of `synth`, `imdct` and
//! `antialias`: the polyphase analysis filterbank (ISO/IEC 11172-3 C.1.3),
//! a long-block MDCT per subband, then the butterflies alias reduction
//! undoes. Every block is long: there is no psychoacoustic model to ask for
//! short ones.

use std::f64::consts::PI;
use std::sync::OnceLock;

use crate::antialias::coefficients;
use crate::synth::window;

struct Tables {
    /// The analysis window `C[i] = D[i] / 32`.
    window: [f32; 512],
    /// `cos((2k + 1)(i - 16) pi / 64)`: subband `k` from the 64 sums `Y[i]`.
    matrix: [[f32; 64]; 32],
    /// The MDCT with its sine window folded in, scaled by 2/18 so the
    /// decoder's unscaled IMDCT and overlap-add give back the input.
    mdct: [[f32; 36]; 18],
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut t = Tables {
            window: window().map(|d| d / 32.0),
            matrix: [[0.0; 64]; 32],
            mdct: [[0.0; 36]; 18],
        };
        for (k, row) in t.matrix.iter_mut().enumerate() {
            for (i, c) in row.iter_mut().enumerate() {
                *c = (PI * ((2 * k + 1) as f64) * (i as f64 - 16.0) / 64.0).cos() as f32;
            }
        }
        for (k, row) in t.mdct.iter_mut().enumerate() {
            for (n, c) in row.iter_mut().enumerate() {
                let sine = (PI / 36.0 * (n as f64 + 0.5)).sin();
                let kernel = (PI / 72.0 * (2 * n + 19) as f64 * (2 * k + 1) as f64).cos();
                *c = (sine * kernel / 9.0) as f32;
            }
        }
        t
    })
}

/// Per-channel state.
#[derive(Debug, Clone)]
pub(crate) struct Analysis {
    /// The last 512 input samples, newest first: `X` of the standard.
    x: [f32; 512],
    /// The previous granule's subband samples, `[subband][slot]`, already
    /// frequency-inverted: the first half of each MDCT block.
    prev: [[f32; 18]; 32],
}

impl Default for Analysis {
    fn default() -> Self {
        Analysis {
            x: [0.0; 512],
            prev: [[0.0; 18]; 32],
        }
    }
}

impl Analysis {
    /// The 576 spectral lines, in bitstream order, of the next 576 input
    /// samples (full scale 1.0).
    ///
    /// The hot loops index plainly: the tests run in debug builds, where every
    /// iterator step is a call.
    pub fn granule(&mut self, input: &[f32], out: &mut [f32; 576]) {
        let t = tables();
        let mut current = [[0.0f32; 18]; 32];
        for slot in 0..18 {
            self.x.copy_within(0..480, 32);
            for i in 0..32 {
                self.x[31 - i] = input[32 * slot + i];
            }
            let mut y = [0.0f32; 64];
            for (i, sum) in y.iter_mut().enumerate() {
                let mut j = i;
                while j < 512 {
                    *sum += t.window[j] * self.x[j];
                    j += 64;
                }
            }
            for (k, subbands) in current.iter_mut().enumerate() {
                let (row, mut sum, mut i) = (&t.matrix[k], 0.0f32, 0);
                while i < 64 {
                    sum += row[i] * y[i];
                    i += 1;
                }
                // Frequency inversion: odd samples of odd subbands.
                subbands[slot] = if k & slot & 1 == 1 { -sum } else { sum };
            }
        }
        for sb in 0..32 {
            let mut block = [0.0f32; 36];
            block[..18].copy_from_slice(&self.prev[sb]);
            block[18..].copy_from_slice(&current[sb]);
            for (k, line) in out[18 * sb..18 * sb + 18].iter_mut().enumerate() {
                let (row, mut sum, mut n) = (&t.mdct[k], 0.0f32, 0);
                while n < 36 {
                    sum += row[n] * block[n];
                    n += 1;
                }
                *line = sum;
            }
            self.prev[sb] = current[sb];
        }
        // The transpose of the decoder's butterflies, which undoes them.
        let cs_ca = coefficients();
        for sb in 1..32 {
            let edge = 18 * sb;
            for (i, &(cs, ca)) in cs_ca.iter().enumerate() {
                let lower = out[edge - 1 - i];
                let upper = out[edge + i];
                out[edge - 1 - i] = lower * cs + upper * ca;
                out[edge + i] = upper * cs - lower * ca;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::antialias::antialias;
    use crate::imdct::Imdct;
    use crate::sideinfo::Granule;
    use crate::synth::Synth;

    /// The decoder's half of the pipeline, without quantization.
    fn round_trip(input: &[f32]) -> Vec<f32> {
        let (mut analysis, mut imdct, mut synth) =
            (Analysis::default(), Imdct::default(), Synth::default());
        let long = Granule::default();
        let mut out = Vec::new();
        for chunk in input.chunks_exact(576) {
            let mut xr = [0.0; 576];
            analysis.granule(chunk, &mut xr);
            antialias(&mut xr, &long);
            let mut slots = [[0.0; 32]; 18];
            imdct.run(&xr, &long, &mut slots);
            for slot in &slots {
                let mut pcm = [0.0; 32];
                synth.run(slot, &mut pcm);
                out.extend_from_slice(&pcm);
            }
        }
        out
    }

    #[test]
    fn analysis_then_synthesis_gives_back_the_input_delayed() {
        let input: Vec<f32> = (0..576 * 12)
            .map(|n| {
                let t = n as f32;
                0.4 * (t * 0.031).sin() + 0.3 * (t * 0.47).sin() + 0.2 * (t * 2.1).cos()
            })
            .collect();
        let output = round_trip(&input);
        let delay = DELAY;
        let (mut signal, mut noise) = (0.0f64, 0.0f64);
        for n in 2000..input.len() - delay {
            let (x, y) = (f64::from(input[n]), f64::from(output[n + delay]));
            signal += x * x;
            noise += (x - y) * (x - y);
        }
        let snr = 10.0 * (signal / noise).log10();
        assert!(snr > 60.0, "SNR {snr:.1} dB at delay {delay}");
    }

    /// Samples from input to decoded output: 481 for the polyphase filters,
    /// 576 for the MDCT overlap.
    const DELAY: usize = 481 + 576;
}
