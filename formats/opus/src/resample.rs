//! From SILK's sample rate to 48 kHz, as the reference does it: twice the rate
//! through all-pass filters, then a short filter between those samples. The
//! standard leaves this step open, but CELT is only in time with SILK if the
//! delay is the reference's.

use crate::fixed::{clip, mul16_low, round};
use crate::tables::RESAMPLE;

/// Samples that the second filter looks back.
const PAST: usize = 8;

#[derive(Clone, Default)]
pub(crate) struct Resampler {
    /// Input held back, so that every rate has the same delay.
    held: Vec<i16>,
    even: [i32; 3],
    odd: [i32; 3],
    past: [i16; PAST],
}

impl Resampler {
    /// From `rate` kHz: 8, 12 or 16.
    pub(crate) fn new(rate: usize) -> Self {
        let delay = match rate {
            8 => 0,
            12 => 4,
            _ => 7,
        };
        Resampler {
            held: vec![0; delay],
            ..Resampler::default()
        }
    }

    /// Adds what `input` gives, 10 ms or more at `rate` kHz, to `out`.
    pub(crate) fn run(&mut self, rate: usize, input: &[i16], out: &mut Vec<i16>) {
        let mut samples = self.held.clone();
        samples.extend_from_slice(input);
        self.held = samples.split_off(input.len());
        // Input samples for each output sample, Q17, rounded up.
        let step = (rate << 17).div_ceil(48);
        for part in samples.chunks(rate * 10) {
            let mut twice = self.past.to_vec();
            for &v in part {
                let v = i32::from(v) << 10;
                twice.push(all_pass(v, &mut self.even, [1746, 14_986, -26_453]));
                twice.push(all_pass(v, &mut self.odd, [6854, 25_769, -9994]));
            }
            for at in (0..part.len() << 17).step_by(step) {
                let place = ((at & 0xFFFF) * 12) >> 16;
                let (before, after) = twice[at >> 16..][..PAST].split_at(PAST / 2);
                let left = before.iter().zip(&RESAMPLE[place]);
                let right = after.iter().rev().zip(&RESAMPLE[11 - place]);
                let products = left
                    .chain(right)
                    .map(|(&v, &f)| i32::from(v) * i32::from(f));
                out.push(clip(round(products.fold(0, i32::wrapping_add), 15)));
            }
            self.past.copy_from_slice(&twice[twice.len() - PAST..]);
        }
    }
}

/// Three all-pass sections, one after another.
fn all_pass(input: i32, state: &mut [i32; 3], factors: [i32; 3]) -> i16 {
    let mut v = input;
    for (i, (state, factor)) in state.iter_mut().zip(factors).enumerate() {
        let rest = v.wrapping_sub(*state);
        let mut change = mul16_low(rest, factor);
        if i == 2 {
            // The last factor is one more than its 16 bits say.
            change = change.wrapping_add(rest);
        }
        let out = state.wrapping_add(change);
        *state = v.wrapping_add(change);
        v = out;
    }
    clip(round(v, 10))
}
