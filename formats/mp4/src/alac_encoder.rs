//! The ALAC encoder.

use crate::alac::{adapt, Golomb, CHANNELS, END, ESCAPE, LFE, MAX_RUN, PAIR, SINGLE};
use crate::bits::BitWriter;

/// Frames in every packet but the last, and the Golomb code's settings, all
/// as Apple's encoder has them.
pub(crate) const FRAMES: usize = 4096;
const HISTORY_RATE: u8 = 40;
const MEAN: u8 = 10;
const LIMIT: u8 = 14;
/// The same rate, in a packet: this many quarters of `HISTORY_RATE`.
const RATE_FACTOR: u32 = 4;
/// Fraction bits of the predictors' weights, and of the channels' mix.
const SHIFT: u32 = 9;
const MIX_SHIFT: u32 = 2;
/// Orders tried for each channel.
const ORDERS: [usize; 2] = [4, 8];

/// The elements that hold 1 to 8 channels, in the order of `CHANNELS`.
const ELEMENTS: [&[u32]; 8] = [
    &[SINGLE],
    &[PAIR],
    &[SINGLE, PAIR],
    &[SINGLE, PAIR, SINGLE],
    &[SINGLE, PAIR, PAIR],
    &[SINGLE, PAIR, PAIR, LFE],
    &[SINGLE, PAIR, PAIR, SINGLE, LFE],
    &[SINGLE, PAIR, PAIR, PAIR, LFE],
];

/// `ALACSpecificConfig`.
pub(crate) fn settings(
    rate: u32,
    channels: usize,
    bits: u32,
    largest: u32,
    bits_per_second: u32,
) -> Vec<u8> {
    let mut out = (FRAMES as u32).to_be_bytes().to_vec();
    out.extend([0, bits as u8, HISTORY_RATE, MEAN, LIMIT, channels as u8]);
    // The longest run, which no decoder uses.
    out.extend(255u16.to_be_bytes());
    out.extend(largest.to_be_bytes());
    out.extend(bits_per_second.to_be_bytes());
    out.extend(rate.to_be_bytes());
    out
}

/// Encodes a stream packet by packet.
pub(crate) struct AlacEncoder {
    bits: u32,
    /// Each channel's weights for each of `ORDERS`, as the last packet left
    /// them, oldest sample first.
    weights: Vec<[Vec<i32>; ORDERS.len()]>,
}

/// One channel of a packet, ready to be written.
struct Plan {
    /// The weights to start with.
    weights: Vec<i32>,
    residuals: Vec<i32>,
    /// Size of the residuals.
    cost: u64,
}

impl AlacEncoder {
    /// For samples of 16, 24 or 32 bits.
    pub(crate) fn new(bits: u32, channels: usize) -> Self {
        AlacEncoder {
            bits,
            weights: vec![ORDERS.map(|order| vec![0; order]); channels],
        }
    }

    /// One packet of `channels`: at most `FRAMES` samples each, in the order
    /// of `Audio`.
    pub(crate) fn encode(&mut self, channels: &[Vec<i32>]) -> Vec<u8> {
        let mut w = BitWriter::default();
        let mut slots = CHANNELS[channels.len() - 1];
        let elements = ELEMENTS[channels.len() - 1];
        for (i, &tag) in elements.iter().enumerate() {
            let instance = elements[..i].iter().filter(|&&other| other == tag).count();
            let (now, rest) = slots.split_at(if tag == PAIR { 2 } else { 1 });
            slots = rest;
            w.write(tag, 3);
            // 12 bits after the instance are 0.
            w.write((instance as u32) << 12, 16);
            self.element(&mut w, channels, now);
        }
        w.write(END, 3);
        w.finish()
    }

    fn element(&mut self, w: &mut BitWriter, channels: &[Vec<i32>], slots: &[usize]) {
        let frames = channels[slots[0]].len();
        // As in Apple's encoder, the prediction sees 16 bits: the rest is
        // mostly noise.
        let low_bits = self.bits - 16;
        let width = 15 + slots.len() as u32;
        let mut high: Vec<Vec<i32>> = Vec::new();
        for &slot in slots {
            high.push(channels[slot].iter().map(|v| v >> low_bits).collect());
        }
        let mut mix_weight = 0;
        if let [left, right] = &mut high[..] {
            mix_weight = mix(left, right);
        }
        let mut plans = Vec::new();
        for (samples, &slot) in high.iter().zip(slots) {
            plans.push(plan(samples, &mut self.weights[slot], width));
        }

        let partial = frames < FRAMES;
        let stored = (self.bits as usize * slots.len() * frames) as u64;
        let mut cost = 16 + (low_bits as usize * slots.len() * frames) as u64;
        for plan in &plans {
            cost += 16 + 16 * plan.weights.len() as u64 + plan.cost;
        }
        let compress = cost < stored;
        w.write(u32::from(partial), 1);
        w.write(if compress { low_bits / 8 } else { 0 }, 2);
        w.write(u32::from(!compress), 1);
        if partial {
            w.write(frames as u32, 32);
        }
        if !compress {
            for i in 0..frames {
                for &slot in slots {
                    w.write(channels[slot][i] as u32, self.bits);
                }
            }
            return;
        }
        w.write(MIX_SHIFT, 8);
        w.write(mix_weight, 8);
        for plan in &plans {
            // Predict once.
            w.write(0, 4);
            w.write(SHIFT, 4);
            w.write(RATE_FACTOR, 3);
            w.write(plan.weights.len() as u32, 5);
            for &weight in plan.weights.iter().rev() {
                w.write(weight as u32, 16);
            }
        }
        if low_bits > 0 {
            for i in 0..frames {
                for &slot in slots {
                    w.write(channels[slot][i] as u32, low_bits);
                }
            }
        }
        for plan in &plans {
            code(&plan.residuals, width, |value, bits| w.write(value, bits));
        }
    }
}

/// Turns two channels into a mix and their difference, if that looks smaller.
/// Returns how much of the left one the mix has, in quarters: 0 leaves them.
fn mix(left: &mut [i32], right: &mut [i32]) -> u32 {
    /// How much a channel moves, by its second differences.
    fn size(samples: impl Iterator<Item = i32>) -> u128 {
        let (mut a, mut b, mut sum) = (0, 0, 1u64);
        for v in samples {
            sum += u64::from((v - 2 * a + b).unsigned_abs());
            (b, a) = (a, v);
        }
        u128::from(sum)
    }
    let pairs = || left.iter().zip(right.iter()).map(|(&l, &r)| (l, r));
    let part = |weight: u32, (l, r): (i32, i32)| r + ((weight as i32 * (l - r)) >> MIX_SHIFT);
    // The size in bits goes with the logarithm, so sizes multiply.
    let side = size(pairs().map(|(l, r)| l - r));
    let apart = size(pairs().map(|(l, _)| l)) * size(pairs().map(|(_, r)| r));
    let mixed = (1..=4).map(|weight| (size(pairs().map(|pair| part(weight, pair))) * side, weight));
    let best = mixed.chain([(apart, 0)]).min();
    let weight = best.map_or(0, |(_, weight)| weight);
    if weight > 0 {
        for (left, right) in left.iter_mut().zip(right) {
            (*left, *right) = (part(weight, (*left, *right)), *left - *right);
        }
    }
    weight
}

/// The smallest of `ORDERS` for `samples` of `width` bits. `weights` are the
/// ones to start from, and become what the packet leaves.
fn plan(samples: &[i32], weights: &mut [Vec<i32>], width: u32) -> Plan {
    let mut best: Option<Plan> = None;
    for weights in weights {
        // Once to fit them to the packet, once more to use them.
        predict(samples, weights, width);
        let start = weights.clone();
        let residuals = predict(samples, weights, width);
        let mut cost = 0;
        code(&residuals, width, |_, bits| cost += u64::from(bits));
        let total = cost + 16 * start.len() as u64;
        if best
            .as_ref()
            .is_none_or(|best| total < best.cost + 16 * best.weights.len() as u64)
        {
            best = Some(Plan {
                weights: start,
                residuals,
                cost,
            });
        }
    }
    best.unwrap_or(Plan {
        weights: Vec::new(),
        residuals: samples.to_vec(),
        cost: u64::MAX / 4,
    })
}

/// What the decoder's `predict` turns back into `samples`.
fn predict(samples: &[i32], weights: &mut [i32], width: u32) -> Vec<i32> {
    let order = weights.len();
    let wrap = |v: i32| v << (32 - width) >> (32 - width);
    let mut out = Vec::with_capacity(samples.len());
    out.extend(samples.first());
    for pair in samples.windows(2).take(order) {
        out.push(wrap(pair[1] - pair[0]));
    }
    for window in samples.windows(order + 2) {
        let (base, before, sample) = (window[0], &window[1..=order], window[order + 1]);
        let mut sum = 1 << (SHIFT - 1);
        for (weight, &v) in weights.iter().zip(before) {
            sum = weight.wrapping_mul(v - base).wrapping_add(sum);
        }
        let residual = wrap(sample.wrapping_sub(base).wrapping_sub(sum >> SHIFT));
        adapt(weights, before, base, residual, SHIFT);
        out.push(residual);
    }
    out
}

/// Gives `write` the codes of `residuals`: values and their lengths in bits.
fn code(residuals: &[i32], width: u32, mut write: impl FnMut(u32, u32)) {
    let rate = u32::from(HISTORY_RATE) * RATE_FACTOR / 4;
    let mut golomb = Golomb::new(MEAN.into(), rate, LIMIT.into());
    let mut put = |n: u32, k: u32, divisor: u32, width: u32| {
        let quotient = n / divisor;
        if quotient >= ESCAPE {
            write((1 << ESCAPE) - 1, ESCAPE);
            write(n, width);
            return;
        }
        // The quotient in ones, a zero, and the remainder.
        let ones = (1 << (quotient + 1)) - 2;
        match n % divisor {
            0 => write(ones << (k - 1), quotient + k),
            rest => write(ones << k | (rest + 1), quotient + 1 + k),
        }
    };
    let mut rest = residuals;
    while let [first, after @ ..] = rest {
        rest = after;
        let k = golomb.parameter();
        let n = golomb.code((first << 1 ^ first >> 31) as u32);
        put(n, k, (1 << k) - 1, width);
        golomb.update(n);
        if let (Some((k, divisor)), false) = (golomb.run(), rest.is_empty()) {
            let zeros = rest.iter().take(MAX_RUN).take_while(|&&v| v == 0).count();
            put(zeros as u32, k, divisor, 16);
            golomb.update_run(zeros);
            rest = &rest[zeros..];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alac::{residuals, AlacDecoder, Config};
    use crate::bits::BitReader;
    use crate::encoder::wrap;

    /// White noise of up to `amplitude`, from a fixed seed.
    fn noise(len: usize, amplitude: i32, mut seed: u64) -> Vec<i32> {
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as i32
        };
        (0..len)
            .map(|_| next() % (2 * amplitude + 1) - amplitude)
            .collect()
    }

    /// A slow triangle with some noise.
    fn tone(len: usize, amplitude: i32, seed: u64) -> Vec<i32> {
        let wave = |i: i32| ((i % 200 - 100).abs() - 50) * (amplitude / 60);
        let noise = noise(len, amplitude / 100, seed);
        noise.iter().zip(0..).map(|(n, i)| wave(i) + n).collect()
    }

    fn decoder(bits: u32, channels: usize) -> AlacDecoder {
        AlacDecoder::new(Config::parse(&settings(8000, channels, bits, 0, 0)).unwrap())
    }

    #[test]
    fn residuals_come_back_from_their_codes() {
        let mut runs = vec![0; 70_000];
        runs.extend([5, 0, 0, 0, -1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7]);
        let extremes = [i16::MAX, i16::MIN, 0, 0, 1, -1, i16::MIN, i16::MAX].map(i32::from);
        let cases = [
            vec![],
            vec![0],
            vec![-1],
            runs,
            extremes.repeat(20),
            noise(5000, 3, 1),
            noise(5000, 32_767, 2),
        ];
        for values in cases {
            let mut w = BitWriter::default();
            let mut bits = 0;
            code(&values, 16, |value, n| {
                bits += n as usize;
                w.write(value, n);
            });
            let bytes = w.finish();
            assert_eq!(bytes.len(), bits.div_ceil(8));
            let mut back = vec![0; values.len()];
            let golomb = Golomb::new(MEAN.into(), HISTORY_RATE.into(), LIMIT.into());
            residuals(&mut BitReader::new(&bytes), golomb, 16, &mut back).unwrap();
            assert!(back == values, "{} values", values.len());
        }
    }

    #[test]
    fn channels_that_share_a_signal_are_mixed() {
        let left = tone(1000, 20_000, 1);
        let quiet = noise(1000, 30, 2);
        // Alike, then one silent.
        let near: Vec<i32> = left.iter().zip(&quiet).map(|(v, n)| v + n).collect();
        assert!(mix(&mut left.clone(), &mut near.clone()) > 0);
        assert_eq!(mix(&mut left.clone(), &mut vec![0; 1000]), 0);
    }

    #[test]
    fn noise_is_stored_and_never_grows_by_more_than_a_header() {
        let channels = vec![noise(FRAMES, 32_767, 1), noise(FRAMES, 32_767, 2)];
        let packet = AlacEncoder::new(16, 2).encode(&channels);
        assert_eq!(packet.len(), FRAMES * 4 + 4);
        let mut alac = decoder(16, 2);
        assert_eq!(alac.decode(&packet).unwrap(), FRAMES);
        assert!(alac.channels == channels);
    }

    /// A packet with what our encoder never writes: 20 bits, none of them
    /// apart, and channels predicted twice.
    fn predicted_twice(channels: &[Vec<i32>], bits: u32) -> Vec<u8> {
        let mut w = BitWriter::default();
        w.write(if channels.len() == 2 { PAIR } else { SINGLE }, 3);
        w.write(0, 16);
        w.write(0b1000, 4);
        w.write(channels[0].len() as u32, 32);
        w.write(0, 16);
        let width = bits + channels.len() as u32 - 1;
        let mut coded = Vec::new();
        for channel in channels {
            let mut weights = vec![7, -120, 500];
            w.write(0xF, 4);
            w.write(SHIFT, 4);
            w.write(RATE_FACTOR, 3);
            w.write(3, 5);
            for &weight in weights.iter().rev() {
                w.write(weight as u32, 16);
            }
            let once = predict(channel, &mut weights, width);
            let mut twice = vec![once[0]];
            let wrap = |v: i32| v << (32 - width) >> (32 - width);
            twice.extend(once.windows(2).map(|pair| wrap(pair[1] - pair[0])));
            coded.push(twice);
        }
        for channel in &coded {
            code(channel, width, |value, n| w.write(value, n));
        }
        w.write(END, 3);
        w.finish()
    }

    fn synthetic(channels: usize) -> Vec<Vec<i32>> {
        (0..channels as u64)
            .map(|c| tone(1500, 500_000, c))
            .collect()
    }

    #[test]
    fn twenty_bits_and_a_second_prediction_decode() {
        for count in [1, 2] {
            let channels = synthetic(count);
            let mut alac = decoder(20, count);
            alac.decode(&predicted_twice(&channels, 20)).unwrap();
            assert!(alac.channels == channels, "{count} channels");
        }
    }

    #[test]
    fn data_and_fill_elements_are_passed_over() {
        let mut w = BitWriter::default();
        // 3 bytes of data, 260 of them from a byte boundary, and 20 of fill.
        w.write(4 << 13 | 3, 16);
        (0..3).for_each(|_| w.write(0xAA, 8));
        w.write(4 << 13 | 1 << 8 | 255, 16);
        w.write(5, 8);
        (0..260).for_each(|_| w.write(0x55, 8));
        w.write(6 << 4 | 15, 7);
        w.write(6, 8);
        (0..20).for_each(|_| w.write(0xFF, 8));
        // A channel of 2 stored samples.
        w.write(SINGLE, 3);
        w.write(0, 16);
        w.write(0b1001, 4);
        w.write(2, 32);
        w.write(-5i32 as u32, 16);
        w.write(6, 16);
        w.write(END, 3);
        let mut alac = decoder(16, 1);
        assert_eq!(alac.decode(&w.finish()).unwrap(), 2);
        assert_eq!(alac.channels, [[-5, 6]]);
    }

    /// Writes files that ffmpeg should decode to the `.s32le` next to them:
    /// `PRIMATERIA_ALAC_DUMP=<dir> cargo test -p primateria-format-mp4 --
    /// --ignored dump`. On 2026-12-21 ffmpeg 6.0 did for both.
    #[test]
    #[ignore = "writes files for ffmpeg, by hand"]
    fn dump_synthetic_streams_for_ffmpeg() {
        let dir = std::env::var("PRIMATERIA_ALAC_DUMP").expect("PRIMATERIA_ALAC_DUMP");
        for count in [1, 2] {
            let channels = synthetic(count);
            let packet = predicted_twice(&channels, 20);
            let file = wrap(&[], 8000, count, 20, 1500, &[packet.len() as u32], &packet);
            let samples = (0..1500).flat_map(|i| channels.iter().map(move |c| c[i] << 12));
            let raw: Vec<u8> = samples.flat_map(i32::to_le_bytes).collect();
            std::fs::write(format!("{dir}/twice-{count}.m4a"), file).unwrap();
            std::fs::write(format!("{dir}/twice-{count}.s32le"), raw).unwrap();
        }
    }
}
