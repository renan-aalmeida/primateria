//! SILK, the speech part of Opus: frames of 20 ms or less at 8, 12 or 16 kHz,
//! from a noisy excitation through a pitch filter and a prediction filter
//! (RFC 6716, section 4.2). Everything is in integers, and the same to the bit
//! as in the reference.

use crate::fixed::{clip, divide, exp2, inverse, mul16, mul16_low, round};
use crate::lpc::{filter, predict, residual, Codebook, Sent, MOST, NB, WB};
use crate::range::RangeDecoder;
use crate::resample::Resampler;
use crate::tables::*;

const THIRDS: [u8; 3] = [171, 85, 0];
const QUARTERS: [u8; 4] = [192, 128, 64, 0];
const FIFTHS: [u8; 5] = [205, 154, 102, 51, 0];
const SIXTHS: [u8; 6] = [213, 171, 128, 85, 43, 0];
const EIGHTHS: [u8; 8] = [224, 192, 160, 128, 96, 64, 32, 0];

/// Samples in 20 ms and in 5 ms, at most.
const FRAME: usize = 320;
const PART: usize = 80;

/// How a frame depends on the one before it in the packet.
#[derive(Clone, Copy, PartialEq)]
enum Link {
    Alone,
    /// Alone, but the pitch filter reaches back at full strength.
    AloneUnscaled,
    Conditional,
}

/// What a frame sends, apart from its pulses.
#[derive(Default)]
struct Side {
    gains: [i32; 4],
    frequencies: Sent,
    /// Quarters from the last frame's frequencies to this one's, for the first
    /// half.
    blend: i32,
    /// 0: nobody speaks, 1: without pitch, 2: with pitch.
    signal: usize,
    offset: usize,
    lag: i32,
    contour: usize,
    period: usize,
    pitch_filters: [usize; 4],
    scale: usize,
    seed: i32,
}

/// The decoder of one channel.
#[derive(Clone)]
struct Channel {
    /// kHz.
    rate: usize,
    /// 5 ms parts in a frame: 2 or 4.
    parts: usize,
    /// The last 20 ms.
    history: Vec<i16>,
    /// The last values out of the prediction filter, Q14.
    synthesis: [i32; MOST],
    /// Q16.
    last_gain: i32,
    last_gain_index: i32,
    last_frequencies: [i32; MOST],
    /// Of the frame before in the packet.
    last_lag: i32,
    last_signal: usize,
    /// No frame decoded since the start or a change of rate.
    fresh: bool,
    resampler: Resampler,
}

impl Channel {
    fn new() -> Self {
        Channel {
            rate: 0,
            parts: 0,
            history: Vec::new(),
            synthesis: [0; MOST],
            last_gain: 1 << 16,
            last_gain_index: 0,
            last_frequencies: [0; MOST],
            last_lag: 0,
            last_signal: 0,
            fresh: true,
            resampler: Resampler::default(),
        }
    }

    fn set_rate(&mut self, rate: usize) {
        if self.rate != rate {
            self.rate = rate;
            self.resampler = Resampler::new(rate);
            self.forget();
        }
    }

    fn forget(&mut self) {
        self.history = vec![0; 20 * self.rate];
        self.synthesis = [0; MOST];
        self.last_gain_index = 10;
        self.fresh = true;
    }

    fn codebook(&self) -> &'static Codebook {
        if self.rate == 16 {
            &WB
        } else {
            &NB
        }
    }

    /// Samples in a frame.
    fn len(&self) -> usize {
        self.parts * self.rate * 5
    }

    /// The part of a frame before its pulses.
    fn side(&mut self, r: &mut RangeDecoder, active: bool, link: Link) -> Side {
        let kind = if active {
            2 + r.symbol(&[232, 158, 10, 0])
        } else {
            r.symbol(&[230, 0])
        };
        let mut side = Side {
            signal: kind >> 1,
            offset: kind & 1,
            ..Side::default()
        };
        for i in 0..self.parts {
            side.gains[i] = if i > 0 || link == Link::Conditional {
                r.symbol(&GAIN_DELTA_CDF) as i32
            } else {
                let high = r.symbol(&GAIN_CDF[side.signal]);
                (high << 3 | r.symbol(&EIGHTHS)) as i32
            };
        }
        let voiced = side.signal == 2;
        side.frequencies = self.codebook().read(r, voiced);
        side.blend = match self.parts {
            4 => r.symbol(&[243, 221, 192, 181, 0]) as i32,
            _ => 4,
        };
        if voiced {
            let mut change = 0;
            if link == Link::Conditional && self.last_signal == 2 {
                change = r.symbol(&LAG_DELTA_CDF) as i32;
            }
            side.lag = if change > 0 {
                self.last_lag + change - 9
            } else {
                let high = r.symbol(&LAG_CDF) * (self.rate >> 1);
                let low = match self.rate {
                    8 => r.symbol(&QUARTERS),
                    12 => r.symbol(&SIXTHS),
                    _ => r.symbol(&EIGHTHS),
                };
                (high + low) as i32
            };
            self.last_lag = side.lag;
            side.contour = r.symbol(match (self.rate, self.parts) {
                (8, 4) => &CONTOUR_NB_CDF,
                (8, _) => &[113, 63, 0],
                (_, 4) => &CONTOUR_CDF,
                _ => &CONTOUR_10_CDF,
            });
            side.period = r.symbol(&[179, 99, 0]);
            for index in &mut side.pitch_filters[..self.parts] {
                *index = r.symbol(match side.period {
                    0 => &LTP_GAIN_0_CDF,
                    1 => &LTP_GAIN_1_CDF,
                    _ => &LTP_GAIN_2_CDF,
                });
            }
            if link == Link::Alone {
                side.scale = r.symbol(&[128, 64, 0]);
            }
        }
        self.last_signal = side.signal;
        side.seed = r.symbol(&QUARTERS) as i32;
        side
    }

    /// The gains of a frame, Q16.
    fn gains(&mut self, side: &Side, link: Link) -> [i32; 4] {
        let mut out = [0; 4];
        for (i, out) in out.iter_mut().enumerate().take(self.parts) {
            let sent = side.gains[i];
            let last = self.last_gain_index;
            let index = if i == 0 && link != Link::Conditional {
                sent.max(last - 16)
            } else {
                // Large steps up count double.
                let change = sent - 4;
                let single = 8 + last;
                last + change + (change - single).max(0)
            };
            self.last_gain_index = index.clamp(0, 63);
            *out = exp2(mul16_low(1_907_825, self.last_gain_index) + 2090);
        }
        out
    }

    /// The prediction filters of the two halves of a frame, Q12.
    fn filters(&mut self, side: &mut Side) -> [[i16; MOST]; 2] {
        let codebook = self.codebook();
        let order = codebook.order;
        let here = codebook.frequencies(&side.frequencies);
        let second = filter(&here[..order]);
        if self.fresh {
            side.blend = 4;
        }
        let mut first = second;
        if side.blend < 4 {
            let mut between = self.last_frequencies;
            for (v, here) in between.iter_mut().zip(here) {
                *v += (side.blend * (here - *v)) >> 2;
            }
            first = filter(&between[..order]);
        }
        self.last_frequencies = here;
        [first, second]
    }

    /// The pitch lag of each part of a frame.
    fn lags(&self, side: &Side) -> [usize; 4] {
        let rate = self.rate as i32;
        let mut out = [0; 4];
        for (i, out) in out.iter_mut().enumerate().take(self.parts) {
            let change = match (rate, self.parts) {
                (8, 4) => CONTOURS_NB[i][side.contour],
                (8, _) => [[0, 1, 0], [0, 0, 1]][i][side.contour],
                (_, 4) => CONTOURS[i][side.contour],
                _ => CONTOURS_10[i][side.contour],
            };
            let lag = 2 * rate + side.lag + i32::from(change);
            *out = lag.clamp(2 * rate, 18 * rate) as usize;
        }
        out
    }

    /// Decodes a frame.
    fn frame(&mut self, r: &mut RangeDecoder, active: bool, link: Link) -> Vec<i16> {
        let mut side = self.side(r, active, link);
        let len = self.len();
        let pulses = pulses(r, side.signal, side.offset, len);
        let gains = self.gains(&side, link);
        let filters = self.filters(&mut side);
        let lags = self.lags(&side);
        let order = self.codebook().order;
        let voiced = side.signal == 2;

        // The excitation, Q14.
        let offset = [[100, 240], [32, 100]][usize::from(voiced)][side.offset] << 4;
        let mut seed = side.seed;
        let excitation: Vec<i32> = pulses[..len]
            .iter()
            .map(|&pulse| {
                seed = seed.wrapping_mul(196_314_165).wrapping_add(907_633_515);
                let value = (pulse << 14) - pulse.signum() * (80 << 4) + offset;
                let value = if seed < 0 { -value } else { value };
                seed = seed.wrapping_add(pulse);
                value
            })
            .collect();

        let part = self.rate * 5;
        let past = self.history.len();
        // The samples, after those of the last 20 ms.
        let mut samples = [0i16; 2 * FRAME];
        samples[..past].copy_from_slice(&self.history);
        // What the pitch filter reads, Q15: the excitation, or what the
        // prediction filter leaves of older samples.
        let mut source = [0i32; 2 * FRAME];
        let mut synthesis = [0i32; MOST + PART];
        synthesis[..MOST].copy_from_slice(&self.synthesis);
        for i in 0..self.parts {
            let start = past + i * part;
            let gain = gains[i];
            let filter = &filters[i / 2][..order];
            let mut change = 1 << 16;
            if gain != self.last_gain {
                change = divide(self.last_gain, gain, 16);
                for v in &mut synthesis[..MOST] {
                    *v = mul16(change, *v);
                }
                self.last_gain = gain;
            }
            let excitation = &excitation[i * part..][..part];
            let mut input = [0i32; PART];
            input[..part].copy_from_slice(excitation);
            if voiced {
                let lag = lags[i];
                let reach = lag + 2;
                if i == 0 || (i == 2 && side.blend < 4) {
                    let mut unit = inverse(gain, 47);
                    if i == 0 {
                        unit = mul16_low(unit, [15_565, 12_288, 8192][side.scale]) << 2;
                    }
                    let from = start - reach - order;
                    let mut rest = [0i16; FRAME];
                    residual(&mut rest, &samples[from..start], filter);
                    for (out, &v) in source[start - reach..start].iter_mut().zip(&rest[order..]) {
                        *out = mul16_low(unit, i32::from(v));
                    }
                } else if change != 1 << 16 {
                    for v in &mut source[start - reach..start] {
                        *v = mul16(change, *v);
                    }
                }
                let taps = match side.period {
                    0 => LTP_0[side.pitch_filters[i]],
                    1 => LTP_1[side.pitch_filters[i]],
                    _ => LTP_2[side.pitch_filters[i]],
                };
                for (n, input) in input[..part].iter_mut().enumerate() {
                    let newest = start + n - lag + 2;
                    let mut sum = 2i32;
                    for (k, tap) in taps.into_iter().enumerate() {
                        sum = sum.wrapping_add(mul16(source[newest - k], i32::from(tap) << 7));
                    }
                    *input = input.wrapping_add(sum << 1);
                    source[start + n] = *input << 1;
                }
            }
            let gain = gain >> 6;
            for n in 0..part {
                let predicted = predict(&synthesis[..MOST + n], filter);
                let value = input[n].saturating_add(predicted.saturating_mul(16));
                synthesis[MOST + n] = value;
                samples[start + n] = clip(round(mul16(value, gain), 8));
            }
            synthesis.copy_within(part..part + MOST, 0);
        }
        self.synthesis.copy_from_slice(&synthesis[..MOST]);
        self.history.copy_from_slice(&samples[len..len + past]);
        self.fresh = false;
        samples[past..past + len].to_vec()
    }
}

/// The pulses of `len` samples (RFC 6716, section 4.2.7.8).
fn pulses(r: &mut RangeDecoder, signal: usize, offset: usize, len: usize) -> [i32; FRAME] {
    let mut out = [0; FRAME];
    let level = r.symbol(&RATE_LEVEL_CDF[signal >> 1]);
    let blocks = len.div_ceil(16);
    let mut counts = [(0, 0); FRAME / 16];
    for count in &mut counts[..blocks] {
        let (mut sum, mut low_bits) = (r.symbol(&PULSES_CDF[level]), 0);
        // 17: a low bit apart for every sample, and another count.
        while sum == 17 {
            low_bits += 1;
            // After ten there cannot be more.
            sum = r.symbol(&PULSES_CDF[9][usize::from(low_bits == 10)..]);
        }
        *count = (sum, low_bits);
    }
    for (block, &(sum, _)) in out.chunks_exact_mut(16).zip(&counts[..blocks]) {
        split(r, block, sum);
    }
    for (block, &(_, low_bits)) in out.chunks_exact_mut(16).zip(&counts[..blocks]) {
        if low_bits > 0 {
            for v in block {
                for _ in 0..low_bits {
                    *v = *v << 1 | r.symbol(&[120, 0]) as i32;
                }
            }
        }
    }
    let table = &SIGN_CDF[2 * signal + offset];
    for (block, &(sum, low_bits)) in out.chunks_exact_mut(16).zip(&counts[..blocks]) {
        if sum > 0 || low_bits > 0 {
            for v in block.iter_mut().filter(|v| **v > 0) {
                if r.symbol(&[table[sum.min(6)], 0]) == 0 {
                    *v = -*v;
                }
            }
        }
    }
    out
}

/// Shares `count` pulses out to `block`, half by half.
fn split(r: &mut RangeDecoder, block: &mut [i32], count: usize) {
    if let [v] = block {
        *v = count as i32;
    } else if count > 0 {
        // The row for `count` comes after those of 2, 3, ... entries.
        let table = &SPLIT_CDF[block.len().ilog2() as usize - 1];
        let row = count * (count + 1) / 2 - 1;
        let first = r.symbol(&table[row..row + count + 1]);
        let (low, high) = block.split_at_mut(block.len() / 2);
        split(r, low, first);
        split(r, high, count - first);
    }
}

/// The SILK decoder: its channels, and what turns mid and side into left and
/// right.
pub(crate) struct Silk {
    channels: [Channel; 2],
    /// Channels of the last packet.
    count: usize,
    /// The last two samples of mid and side.
    ends: [[i16; 2]; 2],
    /// How much of mid is in side, Q13.
    weights: [i32; 2],
    /// The last frame had no side.
    only_mid: bool,
}

impl Silk {
    pub(crate) fn new() -> Self {
        Silk {
            channels: [Channel::new(), Channel::new()],
            count: 0,
            ends: [[0; 2]; 2],
            weights: [0; 2],
            only_mid: false,
        }
    }

    /// Forgets the sound so far.
    pub(crate) fn reset(&mut self) {
        *self = Silk {
            count: self.count,
            ..Silk::new()
        };
    }

    /// Decodes `ms` milliseconds of `count` channels at `rate` kHz, and gives
    /// each of `outputs` channels at 48 kHz.
    pub(crate) fn decode(
        &mut self,
        r: &mut RangeDecoder,
        ms: usize,
        rate: usize,
        count: usize,
        outputs: usize,
    ) -> Vec<Vec<i16>> {
        let frames = ms.div_ceil(20);
        if count > self.count {
            self.channels[1] = Channel::new();
        }
        // From stereo to mono: the right channel's resampler runs out.
        let fading = count == 1 && self.count == 2 && self.channels[0].rate == rate;
        for channel in &mut self.channels[..count] {
            channel.parts = if ms == 10 { 2 } else { 4 };
            channel.set_rate(rate);
        }
        if count == 2 && self.count == 1 {
            self.weights = [0; 2];
            self.ends[1] = [0; 2];
            self.channels[1].resampler = self.channels[0].resampler.clone();
        }
        self.count = count;

        let mut active = [[false; 3]; 2];
        let mut spare = [[false; 3]; 2];
        let mut has_spare = [false; 2];
        for c in 0..count {
            active[c][..frames].fill_with(|| r.chance(1));
            has_spare[c] = r.chance(1);
        }
        for c in 0..count {
            if has_spare[c] {
                let flags = match frames {
                    1 => 1,
                    2 => 1 + r.symbol(&[203, 150, 0]),
                    _ => 1 + r.symbol(&[215, 195, 166, 125, 110, 82, 0]),
                };
                for (i, spare) in spare[c].iter_mut().enumerate() {
                    *spare = flags >> i & 1 == 1;
                }
            }
        }
        // Copies of the last packet's frames, for when it is lost.
        for i in 0..frames {
            for c in 0..count {
                if !spare[c][i] {
                    continue;
                }
                if count == 2 && c == 0 {
                    stereo_weights(r);
                    if !spare[1][i] {
                        r.symbol(&[64, 0]);
                    }
                }
                let link = if i > 0 && spare[c][i - 1] {
                    Link::Conditional
                } else {
                    Link::Alone
                };
                let channel = &mut self.channels[c];
                let side = channel.side(r, true, link);
                pulses(r, side.signal, side.offset, channel.len());
            }
        }

        let mut out = vec![Vec::with_capacity(ms * 48); outputs];
        for i in 0..frames {
            let mut weights = [0; 2];
            let mut only_mid = false;
            if count == 2 {
                weights = stereo_weights(r);
                only_mid = !active[1][i] && r.symbol(&[64, 0]) == 1;
                if self.only_mid && !only_mid {
                    self.channels[1].forget();
                }
            }
            let mut samples = [Vec::new(), Vec::new()];
            for c in 0..count {
                // Two samples of the last frame come first.
                samples[c] = self.ends[c].to_vec();
                if c == 1 && only_mid {
                    samples[c].resize(2 + self.channels[0].len(), 0);
                    continue;
                }
                let link = match i {
                    0 => Link::Alone,
                    _ if c == 1 && self.only_mid => Link::AloneUnscaled,
                    _ => Link::Conditional,
                };
                samples[c].extend(self.channels[c].frame(r, active[c][i], link));
            }
            self.only_mid = only_mid;
            let len = samples[0].len() - 2;
            for (end, samples) in self.ends.iter_mut().zip(&samples[..count]) {
                end.copy_from_slice(&samples[len..]);
            }
            if count == 2 && outputs == 2 {
                let [mid, side] = &mut samples;
                unmix(mid, side, self.weights, weights, rate);
            }
            self.weights = weights;
            let done = out[0].len();
            for c in 0..count.min(outputs) {
                let channel = &mut self.channels[c];
                channel
                    .resampler
                    .run(rate, &samples[c][1..=len], &mut out[c]);
            }
            if count < outputs {
                let [left, right] = &mut out[..] else {
                    continue;
                };
                if fading && i == 0 {
                    let resampler = &mut self.channels[1].resampler;
                    resampler.run(rate, &samples[0][1..=len], right);
                } else {
                    right.extend_from_slice(&left[done..]);
                }
            }
        }
        out
    }
}

/// How much of mid is in side, Q13.
fn stereo_weights(r: &mut RangeDecoder) -> [i32; 2] {
    let both = r.symbol(&STEREO_CDF);
    let [first, second] = [both / 5, both % 5].map(|high| {
        let at = high * 3 + r.symbol(&THIRDS);
        let low = i32::from(STEREO_LEVELS[at]);
        let step = mul16(i32::from(STEREO_LEVELS[at + 1]) - low, 6554);
        low + step * (2 * r.symbol(&FIFTHS) as i32 + 1)
    });
    [first - second, second]
}

/// Mid and side to left and right, one sample late. The weights move from
/// `from` to `to` in 8 ms.
fn unmix(mid: &mut [i16], side: &mut [i16], from: [i32; 2], to: [i32; 2], rate: usize) {
    let steps = 8 * rate;
    let unit = (1 << 16) / steps as i32;
    let step = [0, 1].map(|k| round((to[k] - from[k]) * unit, 16));
    let mut now = from;
    for n in 0..mid.len() - 2 {
        now = match n < steps {
            true => [now[0] + step[0], now[1] + step[1]],
            false => to,
        };
        let [a, b, c] = [mid[n], mid[n + 1], mid[n + 2]].map(i32::from);
        let smooth = (a + c + (b << 1)) << 9;
        let sum = (i32::from(side[n + 1]) << 8)
            .wrapping_add(mul16_low(smooth, now[0]))
            .wrapping_add(mul16_low(b << 11, now[1]));
        side[n + 1] = clip(round(sum, 8));
    }
    for (m, s) in mid[1..].iter_mut().zip(&mut side[1..]) {
        let (a, b) = (i32::from(*m), i32::from(*s));
        (*m, *s) = (clip(a + b), clip(a - b));
    }
}
