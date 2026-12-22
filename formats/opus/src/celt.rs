//! CELT, the music part of Opus: an MDCT whose bands have an energy and a
//! shape (RFC 6716, section 4.3). Samples here go up to 32768.

use std::f32::consts::FRAC_PI_2;

use primateria_core::mdct::{overlap, Imdct};

use crate::allocate::{width, Shape, COUNT};
use crate::range::RangeDecoder;
use crate::shape::{self, Settings};
use crate::tables::{BANDS, ENERGY, ENERGY_MEANS};

/// Samples in a short block, and in the overlap of any two.
const SHORT: usize = 120;
/// Samples that the pitch filter looks back, at most.
const PAST: usize = 1026;
/// log2 of an energy that stands for nothing.
const QUIET: f32 = -28.0;

/// The filter that brings pitch out.
#[derive(Clone, Copy, Default, PartialEq)]
struct Pitch {
    period: usize,
    gain: f32,
    taps: usize,
}

impl Pitch {
    fn read(r: &mut RangeDecoder) -> Self {
        let octave = r.uniform(6);
        let period = (16 << octave) + r.bits(4 + octave) as usize - 1;
        let gain = 0.09375 * (r.bits(3) + 1) as f32;
        let taps = if r.tell() + 2 <= r.len() {
            r.symbol_of(&[2, 1, 0], 2)
        } else {
            0
        };
        Pitch { period, gain, taps }
    }

    /// What the filter adds to `samples[at]`.
    fn at(&self, samples: &[f32], at: usize) -> f32 {
        const TAPS: [[f32; 3]; 3] = [
            [0.306_640_63, 0.217_041_02, 0.129_638_67],
            [0.463_867_2, 0.268_066_4, 0.0],
            [0.799_804_7, 0.100_097_656, 0.0],
        ];
        if self.gain == 0.0 {
            return 0.0;
        }
        let [a, b, c] = TAPS[self.taps];
        let x = &samples[at - self.period.max(15) - 2..][..5];
        self.gain * (a * x[2] + b * (x[1] + x[3]) + c * (x[0] + x[4]))
    }
}

struct Channel {
    /// The last samples, before de-emphasis.
    past: Vec<f32>,
    /// What the last block adds to the next one.
    tail: [f32; SHORT],
    emphasis: f32,
}

/// What a frame leaves for the next ones to build on.
#[derive(Clone)]
struct Energies {
    /// log2, less the means, of each channel's bands.
    now: [[f32; COUNT]; 2],
    /// The same of the last two frames that had no transient.
    last: [[f32; COUNT]; 2],
    before: [[f32; COUNT]; 2],
}

pub(crate) struct Celt {
    /// For blocks of 2.5, 5, 10 and 20 ms.
    transforms: [Imdct; 4],
    slope: [f32; SHORT],
    channels: Vec<Channel>,
    energies: Energies,
    /// Of the last frame and of the one before.
    pitch: [Pitch; 2],
    seed: u32,
}

impl Celt {
    pub(crate) fn new(outputs: usize) -> Self {
        let slope = std::array::from_fn(|i| {
            let sine = (FRAC_PI_2 * (i as f32 + 0.5) / SHORT as f32).sin();
            (FRAC_PI_2 * sine * sine).sin()
        });
        let channel = || Channel {
            past: vec![0.0; PAST],
            tail: [0.0; SHORT],
            emphasis: 0.0,
        };
        Celt {
            transforms: std::array::from_fn(|size| Imdct::new((2 * SHORT) << size)),
            slope,
            channels: (0..outputs).map(|_| channel()).collect(),
            energies: Energies {
                now: [[0.0; COUNT]; 2],
                last: [[QUIET; COUNT]; 2],
                before: [[QUIET; COUNT]; 2],
            },
            pitch: [Pitch::default(); 2],
            seed: 0,
        }
    }

    /// Forgets the sound so far.
    pub(crate) fn reset(&mut self) {
        *self = Celt::new(self.channels.len());
    }

    /// `len` samples in which the last frame fades out, coded as silence in the
    /// bands before `end`.
    pub(crate) fn fade_out(&mut self, end: usize, len: usize) -> Vec<Vec<f32>> {
        let mut silence = RangeDecoder::new(&[0xFF, 0xFF]);
        self.decode(&mut silence, (0, end), 1, len)
    }

    /// The same where a frame is left out: the next one builds on the
    /// energies of the last.
    pub(crate) fn gap(&mut self, len: usize) -> Vec<Vec<f32>> {
        let energies = self.energies.clone();
        let out = self.fade_out(COUNT, len);
        self.energies = energies;
        out
    }

    /// The part of `slope` that new sound has at sample `i` of a crossfade.
    pub(crate) fn fade(&self, i: usize) -> f32 {
        self.slope[i] * self.slope[i]
    }

    /// Decodes a frame of `len` samples with `channels` channels and the bands
    /// from `start` to `end`. Gives the samples of every output channel.
    pub(crate) fn decode(
        &mut self,
        r: &mut RangeDecoder,
        (start, end): (usize, usize),
        channels: usize,
        len: usize,
    ) -> Vec<Vec<f32>> {
        let shape = Shape {
            start,
            end,
            channels,
            size: (len / SHORT).ilog2() as usize,
        };
        let size = shape.size;
        if channels == 1 {
            let [left, right] = &mut self.energies.now;
            for (left, right) in left.iter_mut().zip(right) {
                *left = left.max(*right);
            }
        }

        let total = r.len();
        let silence = r.tell() >= total || (r.tell() == 1 && r.chance(15));
        if silence {
            r.finish();
        }
        let mut pitch = Pitch::default();
        if start == 0 && r.tell() + 16 <= total && r.chance(1) {
            pitch = Pitch::read(r);
        }
        let transient = size > 0 && r.tell() + 3 <= total && r.chance(3);
        self.coarse(r, &shape);
        let resolution = resolution(r, &shape, transient);
        let mut spread = 2;
        if r.tell() + 4 <= total {
            spread = r.symbol_of(&[25, 23, 2, 0], 5);
        }
        let mut left = total << 3;
        let boosts = boosts(r, &shape, &mut left);
        let mut trim = 5;
        if r.tell_eighths() + 48 <= left {
            trim = r.symbol_of(&[126, 124, 119, 109, 87, 41, 19, 9, 4, 2, 0], 7) as i32;
        }
        let mut bits = (total << 3) - r.tell_eighths() - 1;
        let holes = transient && size >= 2 && bits >= (size as i32 + 2) << 3;
        let holes_bit = i32::from(holes) << 3;
        bits -= holes_bit;
        let allocation = shape.allocate(r, &boosts, trim, bits);
        self.fine(r, &shape, &allocation.fine);

        let mut spectra = [vec![0.0; len], vec![0.0; len]];
        let settings = Settings {
            blocks: if transient { 1 << size } else { 1 },
            spread,
            resolution: &resolution,
            total: (total << 3) - holes_bit,
        };
        let filled = shape::decode(
            r,
            &mut self.seed,
            &shape,
            &allocation,
            &settings,
            &mut spectra,
        );
        let fill = holes && r.bits(1) == 1;
        self.last_bits(r, &shape, &allocation.fine, &allocation.last);
        if fill {
            let Energies { now, last, before } = &self.energies;
            let past = |energies: &[[f32; COUNT]; 2], i: usize, c: usize| match channels {
                1 => energies[0][i].max(energies[1][i]),
                _ => energies[c][i],
            };
            let rise = |i: usize, c: usize| now[c][i] - past(last, i, c).min(past(before, i, c));
            let bits = &allocation.shape;
            shape::fill_holes(&mut spectra, &shape, &filled, bits, rise, self.seed);
        }
        if silence {
            self.energies.now[..channels].fill([QUIET; COUNT]);
        }

        for (spectrum, energies) in spectra.iter_mut().zip(&self.energies.now) {
            for i in start..end {
                let energy = (energies[i] + ENERGY_MEANS[i]).min(32.0);
                let level = if silence { 0.0 } else { energy.exp2() };
                let band = usize::from(BANDS[i]) << size..usize::from(BANDS[i + 1]) << size;
                spectrum[band].iter_mut().for_each(|v| *v *= level);
            }
        }
        let outputs = self.channels.len();
        if channels == 2 && outputs == 1 {
            let [left, right] = &mut spectra;
            for (left, right) in left.iter_mut().zip(right) {
                *left = 0.5 * (*left + *right);
            }
        }
        let filters = [self.pitch[1], self.pitch[0], pitch];
        let out = (0..outputs)
            .map(|c| self.synthesize(c, &spectra[c.min(channels - 1)], settings.blocks, &filters))
            .collect();
        self.pitch = [pitch, if size > 0 { pitch } else { self.pitch[0] }];
        self.remember(&shape, transient);
        self.seed = r.range();
        out
    }

    /// The whole part of the energies (RFC 6716, section 4.3.2.1).
    fn coarse(&mut self, r: &mut RangeDecoder, shape: &Shape) {
        const FROM_LAST: [f32; 4] = [29_440.0, 26_112.0, 21_248.0, 16_384.0];
        const FROM_BELOW: [f32; 4] = [30_147.0, 22_282.0, 12_124.0, 6554.0];
        let total = r.len();
        let alone = r.tell() + 3 <= total && r.chance(3);
        let (from_last, from_below) = match alone {
            true => (0.0, 4915.0),
            false => (FROM_LAST[shape.size], FROM_BELOW[shape.size]),
        };
        let table = &ENERGY[2 * shape.size + usize::from(alone)];
        let mut below = [0.0; 2];
        for i in shape.start..shape.end {
            let energies = &mut self.energies.now[..shape.channels];
            for (energies, below) in energies.iter_mut().zip(&mut below) {
                let left = total - r.tell();
                let step = match left {
                    15.. => laplace(r, table[2 * i.min(20)], table[2 * i.min(20) + 1]),
                    2.. => [0, -1, 1][r.symbol_of(&[2, 1, 0], 2)],
                    1.. => -i32::from(r.chance(1)),
                    _ => -1,
                } as f32;
                let energy = &mut energies[i];
                *energy = from_last / 32_768.0 * energy.max(-9.0) + *below + step;
                *below += step - from_below / 32_768.0 * step;
            }
        }
    }

    /// The bits after the point that the allocation gives.
    fn fine(&mut self, r: &mut RangeDecoder, shape: &Shape, bits: &[i32; COUNT]) {
        for i in shape.start..shape.end {
            if bits[i] > 0 {
                for energies in &mut self.energies.now[..shape.channels] {
                    let steps = (1 << bits[i]) as f32;
                    energies[i] += (r.bits(bits[i] as u32) as f32 + 0.5) / steps - 0.5;
                }
            }
        }
    }

    /// One more bit for energies while the frame has some left.
    fn last_bits(
        &mut self,
        r: &mut RangeDecoder,
        shape: &Shape,
        bits: &[i32; COUNT],
        last: &[bool; COUNT],
    ) {
        let mut left = r.len() - r.tell();
        for turn in [false, true] {
            for i in shape.start..shape.end {
                if left < shape.channels as i32 {
                    return;
                }
                if bits[i] < 8 && last[i] == turn {
                    for energies in &mut self.energies.now[..shape.channels] {
                        let step = 1.0 / (2 << bits[i]) as f32;
                        energies[i] += (r.bits(1) as f32 - 0.5) * step;
                        left -= 1;
                    }
                }
            }
        }
    }

    /// Keeps the energies for the next frames.
    fn remember(&mut self, shape: &Shape, transient: bool) {
        let Energies { now, last, before } = &mut self.energies;
        if shape.channels == 1 {
            now[1] = now[0];
        }
        if transient {
            for (last, now) in last.as_flattened_mut().iter_mut().zip(now.as_flattened()) {
                *last = last.min(*now);
            }
        } else {
            *before = *last;
            *last = *now;
        }
        for c in 0..2 {
            for i in (0..shape.start).chain(shape.end..COUNT) {
                now[c][i] = 0.0;
                last[c][i] = QUIET;
                before[c][i] = QUIET;
            }
        }
    }

    /// From the spectrum of a frame to its samples. `filters` are the pitch
    /// filters of the frame before the last, of the last and of this one.
    fn synthesize(
        &mut self,
        channel: usize,
        spectrum: &[f32],
        blocks: usize,
        filters: &[Pitch; 3],
    ) -> Vec<f32> {
        let len = spectrum.len();
        let each = len / blocks;
        let transform = &mut self.transforms[(each / SHORT).ilog2() as usize];
        let channel = &mut self.channels[channel];
        let mut samples = std::mem::take(&mut channel.past);
        samples.resize(PAST + len, 0.0);
        let mut values = vec![0.0; each];
        let mut block = vec![0.0; 2 * each];
        for (b, out) in samples[PAST..].chunks_exact_mut(each).enumerate() {
            let own = spectrum[b..].iter().step_by(blocks);
            values.iter_mut().zip(own).for_each(|(v, x)| *v = *x);
            transform.inverse(&values, &mut block);
            let (left, right) = block.split_at(each);
            let (first, flat) = out.split_at_mut((each + SHORT) / 2);
            overlap(&channel.tail, left, &self.slope, first);
            flat.copy_from_slice(&right[..flat.len()]);
            channel.tail.copy_from_slice(&right[flat.len()..][..SHORT]);
        }
        let [older, old, new] = filters;
        for (part, from, to) in [(0..SHORT, older, old), (SHORT..len, old, new)] {
            for i in part.clone() {
                let at = PAST + i;
                let share = match self.slope.get(i - part.start) {
                    Some(v) if from != to => v * v,
                    _ => 1.0,
                };
                let more = (1.0 - share) * from.at(&samples, at) + share * to.at(&samples, at);
                samples[at] += more;
            }
        }
        let out = samples[PAST..].iter().map(|&v| {
            channel.emphasis = v + 0.850_006_1 * channel.emphasis;
            channel.emphasis
        });
        let out = out.collect();
        samples.drain(..len);
        channel.past = samples;
        out
    }
}

/// A step of the energy, from a Laplace distribution: `zero` is the chance of
/// 0 in 256, `decay` how fast the others fall.
fn laplace(r: &mut RangeDecoder, zero: u8, decay: u8) -> i32 {
    const TOTAL: u32 = 1 << 15;
    let mut size = u32::from(zero) << 7;
    let decay = u32::from(decay) << 6;
    let place = r.place(TOTAL);
    let (mut value, mut low) = (0, 0);
    if place >= size {
        value = 1;
        low = size;
        size = (((TOTAL - 32 - size) * (16_384 - decay)) >> 15) + 1;
        while size > 1 && place >= low + 2 * size {
            size *= 2;
            low += size;
            size = (((size - 2) * decay) >> 15) + 1;
            value += 1;
        }
        if size <= 1 {
            let more = (place - low) >> 1;
            value += more as i32;
            low += 2 * more;
        }
        if place < low + size {
            value = -value;
        } else {
            low += size;
        }
    }
    r.take(low, (low + size).min(TOTAL), TOTAL);
    value
}

/// How each band trades time for frequency (RFC 6716, section 4.3.1).
fn resolution(r: &mut RangeDecoder, shape: &Shape, transient: bool) -> [i32; COUNT] {
    // By block size, transient and choice.
    const CHANGE: [[[[i32; 2]; 2]; 2]; 4] = [
        [[[0, -1], [0, -1]], [[0, -1], [0, -1]]],
        [[[0, -1], [0, -2]], [[1, 0], [1, -1]]],
        [[[0, -2], [0, -3]], [[2, 0], [1, -1]]],
        [[[0, -2], [0, -3]], [[3, 0], [1, -1]]],
    ];
    let choices = &CHANGE[shape.size][usize::from(transient)];
    let mut log = if transient { 2 } else { 4 };
    let mut total = r.len();
    let choose = shape.size > 0 && r.tell() + log < total;
    total -= i32::from(choose);
    let mut out = [0; COUNT];
    let (mut now, mut any) = (false, false);
    for out in &mut out[shape.start..shape.end] {
        if r.tell() + log <= total {
            now ^= r.chance(log as u32);
            any |= now;
        }
        *out = i32::from(now);
        log = if transient { 4 } else { 5 };
    }
    let any = usize::from(any);
    let choice = choose && choices[0][any] != choices[1][any] && r.chance(1);
    for out in &mut out[shape.start..shape.end] {
        *out = choices[usize::from(choice)][*out as usize];
    }
    out
}

/// Bits that some bands get before the rest are shared (RFC 6716, section
/// 4.3.3), which are taken from `left`.
fn boosts(r: &mut RangeDecoder, shape: &Shape, left: &mut i32) -> [i32; COUNT] {
    let mut out = [0; COUNT];
    let mut log = 6;
    let bands = out.iter_mut().enumerate();
    for (i, out) in bands.take(shape.end).skip(shape.start) {
        let values = (shape.channels as i32 * width(i)) << shape.size;
        let step = (values << 3).min(values.max(48));
        let cap = shape.cap(i);
        let mut chance = log;
        while r.tell_eighths() + (chance << 3) < *left && *out < cap {
            if !r.chance(chance as u32) {
                break;
            }
            *out += step;
            *left -= step;
            chance = 1;
        }
        if *out > 0 {
            log = 2.max(log - 1);
        }
    }
    out
}
