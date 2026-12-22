//! From spectra to samples: the inverse MDCT, the windows and the overlap of
//! each frame with the one before.

use std::f64::consts::{FRAC_PI_2, PI};

use primateria_core::mdct::{overlap, Imdct};

use crate::adts::FRAME;
use crate::channel::{Layout, Sequence};

/// Samples a long and a short window advance by.
const SHORT: usize = FRAME / 8;

pub(crate) struct Filterbank {
    long: Imdct,
    short: Imdct,
    /// The rising slopes: sine and Kaiser-Bessel derived, long and short.
    slopes: [[Vec<f32>; 2]; 2],
    block: Vec<f32>,
}

/// What a channel keeps from one frame to the next.
pub(crate) struct Tail {
    /// The second half of the last window, before its slope.
    half: Vec<f32>,
    /// Whether that slope is a long one, and Kaiser-Bessel derived.
    long: bool,
    kaiser: bool,
    /// Samples that are done. Short windows finish some of the next frame's.
    done: Vec<f32>,
}

impl Tail {
    pub(crate) fn new() -> Self {
        Tail {
            half: vec![0.0; FRAME],
            long: true,
            kaiser: false,
            done: Vec::new(),
        }
    }

    /// The next frame's samples.
    pub(crate) fn take(&mut self) -> impl Iterator<Item = f32> + '_ {
        self.done.drain(..FRAME)
    }

    /// Joins the window in `block` to the last one, with a long slope if
    /// both have one there.
    fn join(&mut self, block: &[f32], long: bool, slopes: &[[Vec<f32>; 2]; 2]) {
        let (first, second) = block.split_at(block.len() / 2);
        let slope = &slopes[usize::from(self.kaiser)][usize::from(!(self.long && long))];
        let start = self.done.len();
        let len = (self.half.len() + first.len()) / 2;
        self.done.resize(start + len, 0.0);
        overlap(&self.half, first, slope, &mut self.done[start..]);
        self.half.clear();
        self.half.extend_from_slice(second);
    }
}

impl Filterbank {
    pub(crate) fn new() -> Self {
        Filterbank {
            long: Imdct::new(2 * FRAME),
            short: Imdct::new(2 * SHORT),
            slopes: [
                [sine(FRAME), sine(SHORT)],
                [kaiser(FRAME, 4.0), kaiser(SHORT, 6.0)],
            ],
            block: vec![0.0; 2 * FRAME],
        }
    }

    /// Adds a frame's spectrum to a channel, after which `take` has its
    /// samples, where 32768 is full scale.
    pub(crate) fn add(&mut self, layout: &Layout, spectrum: &[f32], tail: &mut Tail) {
        if layout.sequence == Sequence::Short {
            for spectrum in spectrum.chunks_exact(SHORT) {
                let block = &mut self.block[..2 * SHORT];
                self.short.inverse(spectrum, block);
                block.iter_mut().for_each(|v| *v /= SHORT as f32);
                tail.join(block, false, &self.slopes);
                (tail.long, tail.kaiser) = (false, layout.kaiser);
            }
            return;
        }
        self.long.inverse(spectrum, &mut self.block);
        self.block.iter_mut().for_each(|v| *v /= FRAME as f32);
        let rises_long = layout.sequence != Sequence::Stop;
        tail.join(&self.block, rises_long, &self.slopes);
        tail.long = layout.sequence != Sequence::Start;
        tail.kaiser = layout.kaiser;
    }
}

fn sine(len: usize) -> Vec<f32> {
    let slope = |i| ((i as f64 + 0.5) / len as f64 * FRAC_PI_2).sin() as f32;
    (0..len).map(slope).collect()
}

/// The slope of a window made of the running sum of a Kaiser window.
fn kaiser(len: usize, alpha: f64) -> Vec<f32> {
    let weight = |i: usize| {
        let x = 2.0 * i as f64 / len as f64 - 1.0;
        bessel(PI * alpha * (1.0 - x * x).sqrt())
    };
    let total: f64 = (0..=len).map(weight).sum();
    let mut sum = 0.0;
    let mut slope = |i| {
        sum += weight(i);
        (sum / total).sqrt() as f32
    };
    (0..len).map(&mut slope).collect()
}

/// The modified Bessel function of the first kind and order 0.
fn bessel(x: f64) -> f64 {
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..60 {
        term *= (x / 2.0 / f64::from(k)).powi(2);
        sum += term;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slopes_are_power_complementary() {
        for slope in Filterbank::new().slopes.concat() {
            for (a, b) in slope.iter().zip(slope.iter().rev()) {
                assert!((a * a + b * b - 1.0).abs() < 1e-6);
            }
        }
    }
}
