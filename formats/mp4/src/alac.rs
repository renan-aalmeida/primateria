//! Apple Lossless: what the decoder and the encoder share, and the decoder.
//! After Apple's description and reference decoder
//! (<https://github.com/macosforge/alac>).

use primateria_core::{Error, Result};

use crate::bits::BitReader;

/// Where each channel goes, in the order ALAC stores them, for 1 to 8
/// channels: the centre first, then the pairs, and the LFE last.
pub(crate) const CHANNELS: [&[usize]; 8] = [
    &[0],
    &[0, 1],
    &[2, 0, 1],
    &[2, 0, 1, 3],
    &[2, 0, 1, 3, 4],
    &[2, 0, 1, 4, 5, 3],
    &[2, 0, 1, 4, 5, 6, 3],
    &[2, 6, 7, 0, 1, 4, 5, 3],
];

/// Element tags.
pub(crate) const SINGLE: u32 = 0;
pub(crate) const PAIR: u32 = 1;
pub(crate) const LFE: u32 = 3;
const DATA: u32 = 4;
const FILL: u32 = 6;
pub(crate) const END: u32 = 7;

/// More frames in a packet than any encoder writes: Apple's stops at 16384.
const MAX_FRAMES: u32 = 1 << 16;
/// An order that means something else: each sample from the one before.
const DELTA: usize = 31;
/// Prefixes this long come before a value written in full.
pub(crate) const ESCAPE: u32 = 9;
/// The longest run of zeros in one code.
pub(crate) const MAX_RUN: usize = 0xFFFF;

/// The state of the adaptive Golomb code: `mean` follows the size of the
/// residuals, times 512.
#[derive(Clone, Copy)]
pub(crate) struct Golomb {
    mean: u32,
    rate: u32,
    limit: u32,
    /// The value before was a run of zeros, so this one is not zero.
    after_run: u32,
}

impl Golomb {
    /// From a packet's `rate`, and `mean` and `limit` of the stream.
    pub(crate) fn new(mean: u32, rate: u32, limit: u32) -> Self {
        Golomb {
            mean,
            rate,
            limit,
            after_run: 0,
        }
    }

    /// The parameter of the next residual's code.
    pub(crate) fn parameter(&self) -> u32 {
        ((self.mean >> 9) + 3).ilog2().min(self.limit)
    }

    /// The number in the next residual's code, for `folded`: twice its size,
    /// less one if it is negative.
    pub(crate) fn code(&self, folded: u32) -> u32 {
        folded - self.after_run
    }

    /// Takes in that number and returns `folded`.
    pub(crate) fn update(&mut self, code: u32) -> u32 {
        let folded = code.wrapping_add(self.after_run);
        self.mean = if code > 0xFFFF {
            0xFFFF
        } else {
            let old = self.rate.wrapping_mul(self.mean) >> 9;
            let new = self.rate.wrapping_mul(folded);
            new.wrapping_add(self.mean).wrapping_sub(old)
        };
        self.after_run = 0;
        folded
    }

    /// The parameter and the divisor of a run of zeros, if one is next.
    pub(crate) fn run(&self) -> Option<(u32, u32)> {
        let k =
            (self.mean < 128).then(|| self.mean.leading_zeros() - 24 + ((self.mean + 16) >> 6))?;
        Some((k, ((1 << k) - 1) & ((1 << self.limit.min(16)) - 1)))
    }

    /// Takes in a run of `zeros`.
    pub(crate) fn update_run(&mut self, zeros: usize) {
        self.mean = 0;
        self.after_run = u32::from(zeros < MAX_RUN);
    }
}

/// The number in a code: a unary quotient, then a remainder of `k` bits that
/// is one bit shorter for 0; or `ESCAPE` ones and `width` bits.
#[inline]
fn read_code(r: &mut BitReader, k: u32, divisor: u32, width: u32) -> u32 {
    let word = r.peek();
    let quotient = word.leading_ones();
    if quotient >= ESCAPE {
        r.skip((ESCAPE + width) as usize);
        return (word << ESCAPE >> (64 - width)) as u32;
    }
    let rest = (word << (quotient + 1) >> (64 - k)) as u32;
    let long = rest >= 2;
    r.skip((quotient + k + u32::from(long)) as usize);
    quotient * divisor + if long { rest - 1 } else { 0 }
}

/// Adds to each residual in `buf` what the samples before it predict. The
/// weights in `coefs`, oldest sample first, follow the signal. Samples have
/// `width` bits.
fn predict(buf: &mut [i32], coefs: &mut [i32], shift: u32, width: u32) {
    let order = coefs.len();
    let wrap = |v: i32| v << (32 - width) >> (32 - width);
    if order == 0 {
        return;
    }
    let start = if order == DELTA { buf.len() } else { order + 1 };
    for i in 1..start.min(buf.len()) {
        buf[i] = wrap(buf[i].wrapping_add(buf[i - 1]));
    }
    for i in start..buf.len() {
        let (before, rest) = buf[i - order - 1..].split_at_mut(order + 1);
        let (base, before) = (before[0], &before[1..]);
        let residual = rest[0];
        let mut sum = 1 << (shift - 1);
        for (coef, &v) in coefs.iter().zip(before) {
            sum = coef.wrapping_mul(v.wrapping_sub(base)).wrapping_add(sum);
        }
        rest[0] = wrap(residual.wrapping_add(base).wrapping_add(sum >> shift));
        adapt(coefs, before, base, residual, shift);
    }
}

/// Moves `coefs` one step each towards what would have made `residual`
/// smaller, until that would have been enough.
#[inline]
pub(crate) fn adapt(coefs: &mut [i32], before: &[i32], base: i32, residual: i32, shift: u32) {
    let sign = residual.signum();
    let mut left = residual;
    for (weight, (coef, &v)) in (1..).zip(coefs.iter_mut().zip(before)) {
        if left.wrapping_mul(sign) <= 0 {
            break;
        }
        let diff = base.wrapping_sub(v);
        let step = diff.signum() * sign;
        *coef = i32::from((*coef - step) as i16);
        left = left.wrapping_sub((step.wrapping_mul(diff) >> shift).wrapping_mul(weight));
    }
}

/// The stream's settings: `ALACSpecificConfig`.
pub(crate) struct Config {
    pub(crate) rate: u32,
    pub(crate) channels: usize,
    pub(crate) bits: u32,
    frames: u32,
    /// The Golomb code's settings.
    history_rate: u32,
    mean: u32,
    limit: u32,
}

impl Config {
    pub(crate) fn parse(cookie: &[u8]) -> Result<Self> {
        let Some(
            &[f0, f1, f2, f3, version, bits, history_rate, mean, limit, channels, _, _, _, _, _, _, _, _, _, _, r0, r1, r2, r3],
        ) = cookie.first_chunk::<24>()
        else {
            return Err(Error::Corrupt("alac: truncated settings"));
        };
        let frames = u32::from_be_bytes([f0, f1, f2, f3]);
        if version != 0 {
            return Err(Error::UnsupportedFeature("alac: newer version"));
        }
        if !matches!(bits, 16 | 20 | 24 | 32) {
            return Err(Error::UnsupportedFeature("alac: bit depth"));
        }
        if !(1..=8).contains(&channels) {
            return Err(Error::UnsupportedFeature("alac: more than 8 channels"));
        }
        if frames > MAX_FRAMES {
            return Err(Error::LimitExceeded("alac: packet length"));
        }
        Ok(Config {
            rate: u32::from_be_bytes([r0, r1, r2, r3]),
            channels: usize::from(channels),
            bits: u32::from(bits),
            frames,
            history_rate: u32::from(history_rate),
            mean: u32::from(mean),
            limit: u32::from(limit),
        })
    }
}

/// Decodes the packets of a stream one by one.
pub(crate) struct AlacDecoder {
    config: Config,
    /// The last packet's samples, one channel each, in the order of `Audio`.
    pub(crate) channels: Vec<Vec<i32>>,
}

/// How the residuals of one channel become samples.
struct Predictor {
    twice: bool,
    shift: u32,
    history_rate: u32,
    coefs: Vec<i32>,
}

impl Predictor {
    fn read(r: &mut BitReader) -> Result<Self> {
        let twice = r.read(4)? != 0;
        let shift = r.read(4)?;
        let history_rate = r.read(3)?;
        let order = r.read(5)? as usize;
        if shift == 0 && (1..DELTA).contains(&order) {
            return Err(Error::Corrupt("alac: predictor without a shift"));
        }
        // Stored from the newest sample on.
        let mut coefs = vec![0; order];
        for coef in coefs.iter_mut().rev() {
            *coef = r.read_signed(16)?;
        }
        Ok(Predictor {
            twice,
            shift,
            history_rate,
            coefs,
        })
    }
}

impl AlacDecoder {
    pub(crate) fn new(config: Config) -> Self {
        AlacDecoder {
            channels: vec![Vec::new(); config.channels],
            config,
        }
    }

    /// Decodes `packet` into `channels` and returns its number of frames.
    pub(crate) fn decode(&mut self, packet: &[u8]) -> Result<usize> {
        let r = &mut BitReader::new(packet);
        let order = CHANNELS[self.config.channels - 1];
        let mut done = 0;
        let mut frames = 0;
        while done < order.len() {
            let count = match r.read(3)? {
                SINGLE | LFE => 1,
                PAIR => 2,
                DATA => {
                    r.read(4)?;
                    let aligned = r.read(1)? == 1;
                    let mut bytes = r.read(8)?;
                    if bytes == 255 {
                        bytes += r.read(8)?;
                    }
                    if aligned {
                        r.align();
                    }
                    r.skip(bytes as usize * 8);
                    continue;
                }
                FILL => {
                    let mut bytes = r.read(4)?;
                    if bytes == 15 {
                        bytes += r.read(8)?;
                        bytes -= 1;
                    }
                    r.skip(bytes as usize * 8);
                    continue;
                }
                END => return Err(Error::Corrupt("alac: missing channel")),
                _ => return Err(Error::UnsupportedFeature("alac: packet element")),
            };
            let slots = order
                .get(done..done + count)
                .ok_or(Error::Corrupt("alac: too many channels"))?;
            let read = self.element(r, slots)?;
            if done > 0 && read != frames {
                return Err(Error::Corrupt("alac: channels of different length"));
            }
            frames = read;
            done += count;
        }
        Ok(frames)
    }

    /// One channel, or two that were stored together, into `slots`.
    fn element(&mut self, r: &mut BitReader, slots: &[usize]) -> Result<usize> {
        let config = &self.config;
        // Its instance, then 12 bits that are 0.
        r.read(16)?;
        let partial = r.read(1)? == 1;
        let mut low_bits = r.read(2)? * 8;
        let stored = r.read(1)? == 1;
        let frames = if partial { r.read(32)? } else { config.frames };
        if frames == 0 || frames > config.frames {
            return Err(Error::Corrupt("alac: packet length"));
        }
        let frames = frames as usize;
        for &slot in slots {
            self.channels[slot].clear();
            self.channels[slot].resize(frames, 0);
        }
        if stored {
            for i in 0..frames {
                for &slot in slots {
                    self.channels[slot][i] = r.read_signed(config.bits)?;
                }
            }
            return Ok(frames);
        }

        if config.limit == 0 {
            return Err(Error::Corrupt("alac: Rice limit is 0"));
        }
        // The difference of two channels needs one bit more.
        let width = (config.bits + slots.len() as u32 - 1)
            .checked_sub(low_bits)
            .filter(|width| (1..=32).contains(width))
            .ok_or(Error::Corrupt("alac: sample width"))?;
        let mix_shift = r.read(8)?;
        let mix_weight = r.read_signed(8)?;
        let mut predictors = Vec::with_capacity(slots.len());
        for _ in slots {
            predictors.push(Predictor::read(r)?);
        }
        // The low bits of every sample, stored as they are.
        let mut low = *r;
        r.skip(low_bits as usize * slots.len() * frames);
        for (&slot, predictor) in slots.iter().zip(&mut predictors) {
            let buf = &mut self.channels[slot][..];
            let rate = config.history_rate * predictor.history_rate / 4;
            residuals(r, Golomb::new(config.mean, rate, config.limit), width, buf)?;
            if predictor.twice {
                predict(buf, &mut [0; DELTA], 0, width);
            }
            predict(buf, &mut predictor.coefs, predictor.shift, width);
        }

        if let (&[a, b], true) = (slots, mix_weight != 0) {
            if mix_shift > 31 {
                return Err(Error::Corrupt("alac: channel mix"));
            }
            // `a < b` in every pair of `CHANNELS`.
            let (first, second) = self.channels.split_at_mut(b);
            for (left, right) in first[a].iter_mut().zip(&mut second[0]) {
                let (mix, side) = (*left, *right);
                *right = mix.wrapping_sub(mix_weight.wrapping_mul(side) >> mix_shift);
                *left = right.wrapping_add(side);
            }
        }
        if low_bits > 0 {
            for i in 0..frames {
                for &slot in slots {
                    let sample = &mut self.channels[slot][i];
                    *sample = *sample << low_bits | low.read(low_bits)? as i32;
                }
            }
        }
        // A corrupt packet's samples can be wider than they may be.
        low_bits = 32 - config.bits;
        for &slot in slots {
            for sample in &mut self.channels[slot] {
                *sample = *sample << low_bits >> low_bits;
            }
        }
        Ok(frames)
    }
}

/// Fills `out`, all zeros, with residuals of `width` bits.
pub(crate) fn residuals(
    r: &mut BitReader,
    mut golomb: Golomb,
    width: u32,
    out: &mut [i32],
) -> Result<()> {
    let mut i = 0;
    while i < out.len() {
        let k = golomb.parameter();
        let folded = golomb.update(read_code(r, k, (1 << k) - 1, width));
        out[i] = (folded >> 1) as i32 ^ -((folded & 1) as i32);
        i += 1;
        if i < out.len() {
            if let Some((k, divisor)) = golomb.run() {
                let zeros = read_code(r, k, divisor, 16) as usize;
                golomb.update_run(zeros);
                i += zeros;
            }
        }
    }
    r.check()?;
    if i > out.len() {
        return Err(Error::Corrupt("alac: run past the end"));
    }
    Ok(())
}
