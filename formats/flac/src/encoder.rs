//! FLAC encoder: fixed predictors, Rice partitions, the best stereo mode.

use primateria_core::{tags, EncodeOptions, Encoder, Error, Object, Result, Samples};

use crate::bits::{crc16, crc8, BitWriter};
use crate::decoder::{block_size_of, DEPTHS, FIXED, MAGIC, RATES};

const BLOCK: usize = 4096;
const MAX_PARTITION_ORDER: u32 = 8;
/// Rice parameters reach 30 with 5-bit fields; 4-bit fields stop at 14.
const MAX_PARAM: usize = 30;

#[derive(Debug, Default, Clone, Copy)]
pub struct FlacEncoder;

impl Encoder for FlacEncoder {
    /// `U8` is written as 8-bit FLAC (minus 128), `I16`, `I24` and `I32` as
    /// 16-, 24- and 32-bit. STREAMINFO has the real frame sizes and sample
    /// count and an all-zero (unknown) MD5. Output is deterministic.
    ///
    /// Errors: `ClassMismatch` for a non-audio object;
    /// `WouldLoseData("flac: float samples")` for `F32`;
    /// `UnsupportedFeature("flac: more than 8 channels")`,
    /// `UnsupportedFeature("flac: sample rate above 1048575 Hz")`,
    /// `UnsupportedFeature("flac: sample format")` for a future `Samples`
    /// variant; and, since the buffer's fields are public, the
    /// `AudioBuffer::new` `Corrupt` errors for an invalid buffer.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let audio = obj.audio()?;
        let buffer = &audio.buffer;
        let channels = usize::from(buffer.channels);
        if buffer.sample_rate == 0 {
            return Err(Error::Corrupt("audio: zero sample rate"));
        }
        if channels == 0 {
            return Err(Error::Corrupt("audio: zero channels"));
        }
        if buffer.samples.len() % channels != 0 {
            return Err(Error::Corrupt("audio: samples not a multiple of channels"));
        }
        if channels > 8 {
            return Err(Error::UnsupportedFeature("flac: more than 8 channels"));
        }
        if buffer.sample_rate >= 1 << 20 {
            return Err(Error::UnsupportedFeature(
                "flac: sample rate above 1048575 Hz",
            ));
        }
        let (rate, frames) = (buffer.sample_rate, buffer.samples.len() / channels);
        let mut out = match &buffer.samples {
            Samples::U8(s) => encode_pcm(rate, channels, 8, frames, |i| i64::from(s[i]) - 128),
            Samples::I16(s) => encode_pcm(rate, channels, 16, frames, |i| i64::from(s[i])),
            Samples::I24(s) => {
                if s.iter().any(|v| !(-(1 << 23)..1 << 23).contains(v)) {
                    return Err(Error::Corrupt("audio: 24-bit sample out of range"));
                }
                encode_pcm(rate, channels, 24, frames, |i| i64::from(s[i]))
            }
            Samples::I32(s) => encode_pcm(rate, channels, 32, frames, |i| i64::from(s[i])),
            Samples::F32(_) => return Err(Error::WouldLoseData("flac: float samples")),
            _ => return Err(Error::UnsupportedFeature("flac: sample format")),
        };
        if !audio.meta.tags.is_empty() {
            let comments = tags::to_vorbis(&audio.meta.tags);
            // The last metadata block, type 4, after STREAMINFO, which is not the last now.
            let header = (0x84 << 24 | comments.len() as u32).to_be_bytes();
            out[MAGIC.len()] = 0;
            let at = MAGIC.len() + 4 + 34;
            out.splice(at..at, header.into_iter().chain(comments));
        }
        Ok(out)
    }
}

/// A whole stream of `frames` interleaved `bits`-bit samples, read through
/// `sample`, in `BLOCK`-sample frames.
pub(crate) fn encode_pcm(
    rate: u32,
    channels: usize,
    bits: u32,
    frames: usize,
    sample: impl Fn(usize) -> i64,
) -> Vec<u8> {
    let mut w = BitWriter::default();
    w.bytes.extend_from_slice(MAGIC);
    let info_at = w.bytes.len();
    // STREAMINFO goes here once the frame sizes are known.
    w.bytes.extend_from_slice(&[0; 4 + 34]);
    let mut chans = vec![Vec::with_capacity(BLOCK); channels];
    let (mut min_frame, mut max_frame) = (u64::MAX, 0);
    for (number, start) in (0..frames).step_by(BLOCK).enumerate() {
        let len = BLOCK.min(frames - start);
        for (c, chan) in chans.iter_mut().enumerate() {
            chan.clear();
            chan.extend((start..start + len).map(|f| sample(f * channels + c)));
        }
        let at = w.bytes.len();
        write_frame(&mut w, &chans, bits, rate, number as u64, false);
        let size = (w.bytes.len() - at) as u64;
        min_frame = min_frame.min(size);
        max_frame = max_frame.max(size);
    }

    let mut info = BitWriter::default();
    info.write(0x80, 8); // last metadata block, type 0
    info.write(34, 24);
    // Every block but the last has BLOCK samples, which is what the min and
    // max block sizes describe.
    info.write(BLOCK as u64, 16);
    info.write(BLOCK as u64, 16);
    // 0 means unknown, for a stream without frames.
    info.write(if max_frame == 0 { 0 } else { min_frame }, 24);
    info.write(max_frame, 24);
    info.write(u64::from(rate), 20);
    info.write(channels as u64 - 1, 3);
    info.write(u64::from(bits) - 1, 5);
    let total = frames as u64;
    info.write(if total < 1 << 36 { total } else { 0 }, 36);
    // An all-zero MD5 means it was not computed.
    info.bytes.extend_from_slice(&[0; 16]);
    w.bytes[info_at..info_at + info.bytes.len()].copy_from_slice(&info.bytes);
    w.bytes
}

/// One frame of `chans` (one block each, equal lengths, at least 1 sample).
/// `number` is the frame number, or with `variable` the first sample's.
pub(crate) fn write_frame(
    w: &mut BitWriter,
    chans: &[Vec<i64>],
    bits: u32,
    rate: u32,
    number: u64,
    variable: bool,
) {
    let block = chans[0].len();
    let (assignment, plans) = plan_frame(chans, bits);
    let start = w.bytes.len();
    w.write(0xFFF8 | u64::from(variable), 16);
    let block_code = (1..16)
        .find(|&code| block_size_of(code) == Some(block as u32))
        .unwrap_or(if block <= 256 { 6 } else { 7 });
    let rate_code = match RATES.iter().position(|&r| r == rate) {
        Some(i) => i as u64 + 1,
        None if rate % 1000 == 0 && rate / 1000 <= 255 => 12,
        None if rate <= 0xFFFF => 13,
        None if rate % 10 == 0 && rate / 10 <= 0xFFFF => 14,
        None => 0,
    };
    let depth_code = DEPTHS.iter().position(|&d| d == bits).map_or(0, |i| i + 1);
    w.write(block_code, 4);
    w.write(rate_code, 4);
    w.write(assignment, 4);
    w.write(depth_code as u64, 3);
    w.write(0, 1);
    write_coded_number(w, number);
    match block_code {
        6 => w.write(block as u64 - 1, 8),
        7 => w.write(block as u64 - 1, 16),
        _ => {}
    }
    match rate_code {
        12 => w.write(u64::from(rate / 1000), 8),
        13 => w.write(u64::from(rate), 16),
        14 => w.write(u64::from(rate / 10), 16),
        _ => {}
    }
    w.write(u64::from(crc8(&w.bytes[start..])), 8);
    for plan in &plans {
        plan.write(w);
    }
    w.align();
    w.write(u64::from(crc16(&w.bytes[start..])), 16);
}

/// The UTF-8-style coding of `n < 2^36`, 1 to 7 bytes.
fn write_coded_number(w: &mut BitWriter, n: u64) {
    if n < 0x80 {
        w.write(n, 8);
        return;
    }
    let significant = 64 - n.leading_zeros();
    // A `len`-byte form holds 5 * len + 1 bits.
    let len = (2..=7).find(|&len| significant <= 5 * len + 1).unwrap_or(7);
    w.write(((0xFF00 >> len) & 0xFF) | (n >> (6 * (len - 1))), 8);
    for i in (0..len - 1).rev() {
        w.write(0x80 | ((n >> (6 * i)) & 0x3F), 8);
    }
}

/// The channel assignment code and a subframe plan per channel.
fn plan_frame(chans: &[Vec<i64>], bits: u32) -> (u64, Vec<Plan>) {
    let independent = || -> Vec<Plan> { chans.iter().map(|chan| plan(chan, bits)).collect() };
    let [left, right] = chans else {
        return (chans.len() as u64 - 1, independent());
    };
    // The side channel of 32-bit audio would need 33 bits.
    if bits == 32 {
        return (1, independent());
    }
    let mid: Vec<i64> = left.iter().zip(right).map(|(l, r)| (l + r) >> 1).collect();
    let side: Vec<i64> = left.iter().zip(right).map(|(l, r)| l - r).collect();
    let plans = [
        plan(left, bits),
        plan(right, bits),
        plan(&mid, bits),
        plan(&side, bits + 1),
    ];
    // (assignment, first channel, second channel), indexing `plans`; the
    // first of equal sizes wins.
    let modes = [(1, 0, 1), (8, 0, 3), (9, 3, 1), (10, 2, 3)];
    let (code, a, b) = modes
        .into_iter()
        .min_by_key(|&(_, a, b)| plans[a].cost + plans[b].cost)
        .unwrap_or(modes[0]);
    (code, vec![plans[a].clone(), plans[b].clone()])
}

#[derive(Clone)]
struct Plan {
    /// Size in bits.
    cost: u64,
    wasted: u32,
    /// Bits per sample after removing the wasted ones.
    bits: u32,
    /// The samples shifted right by `wasted`; one value for CONSTANT.
    samples: Vec<i64>,
    kind: Kind,
}

#[derive(Clone)]
enum Kind {
    Constant,
    Verbatim,
    Fixed {
        order: usize,
        residual: Vec<i64>,
        rice: Rice,
    },
}

#[derive(Clone)]
struct Rice {
    five_bit: bool,
    partition_order: u32,
    params: Vec<Param>,
}

#[derive(Clone, Copy)]
enum Param {
    Rice(u32),
    /// Stored as `bits`-bit two's complement values.
    Escape(u32),
}

/// The smallest subframe for `samples`, `bits`-bit values: CONSTANT,
/// VERBATIM or FIXED of order 0 to 4, after removing wasted bits.
fn plan(samples: &[i64], bits: u32) -> Plan {
    let first = samples[0];
    if samples.iter().all(|&v| v == first) {
        return Plan {
            cost: 8 + u64::from(bits),
            wasted: 0,
            bits,
            samples: vec![first],
            kind: Kind::Constant,
        };
    }
    // Not all equal, so not all zero.
    let wasted = samples
        .iter()
        .fold(0, |acc, v| acc | v)
        .trailing_zeros()
        .min(bits - 1);
    let samples: Vec<i64> = samples.iter().map(|v| v >> wasted).collect();
    let bits = bits - wasted;
    // Padding bit, type, wasted flag and the unary count of wasted bits.
    let header = 8 + u64::from(wasted);
    let n = samples.len() as u64;
    let mut best = Plan {
        cost: header + n * u64::from(bits),
        wasted,
        bits,
        samples,
        kind: Kind::Verbatim,
    };
    let limit = i64::from(i32::MAX);
    for (order, coefs) in FIXED.iter().enumerate() {
        if best.samples.len() <= order {
            break;
        }
        let residual: Vec<i64> = (order..best.samples.len())
            .map(|i| {
                let prediction: i64 = coefs
                    .iter()
                    .zip(best.samples[..i].iter().rev())
                    .map(|(c, x)| c * x)
                    .sum();
                best.samples[i] - prediction
            })
            .collect();
        // Decoders keep residuals in 32 bits.
        if residual.iter().any(|r| !(-limit..=limit).contains(r)) {
            continue;
        }
        let (rice_cost, rice) = plan_rice(&residual, order);
        let cost = header + order as u64 * u64::from(bits) + rice_cost;
        if cost < best.cost {
            best.cost = cost;
            best.kind = Kind::Fixed {
                order,
                residual,
                rice,
            };
        }
    }
    best
}

/// Per partition: the value count, `sums[k]` = the sum of `folded >> k`,
/// and the bits an escape needs (0 when every value is 0).
#[derive(Clone, Copy)]
struct Stats {
    count: u64,
    sums: [u64; MAX_PARAM + 1],
    width: u32,
}

/// The smallest residual coding over partition orders 0..=8, with the best
/// Rice parameter or an escape per partition; returns its size in bits.
fn plan_rice(residual: &[i64], order: usize) -> (u64, Rice) {
    let block = residual.len() + order;
    let finest = (0..=MAX_PARTITION_ORDER)
        .rev()
        .find(|&p| block % (1 << p) == 0 && block >> p > order)
        .unwrap_or(0);
    let size = block >> finest;
    let mut level: Vec<Stats> = (0..1usize << finest)
        .map(|p| {
            let start = (p * size).saturating_sub(order);
            stats(&residual[start..(p + 1) * size - order])
        })
        .collect();
    let mut best = (
        u64::MAX,
        Rice {
            five_bit: false,
            partition_order: 0,
            params: Vec::new(),
        },
    );
    for partition_order in (0..=finest).rev() {
        for five_bit in [false, true] {
            let (cost, params) = level_cost(&level, five_bit);
            if cost < best.0 {
                let rice = Rice {
                    five_bit,
                    partition_order,
                    params,
                };
                best = (cost, rice);
            }
        }
        level = level
            .chunks_exact(2)
            .map(|pair| merge(pair[0], pair[1]))
            .collect();
    }
    best
}

fn stats(residual: &[i64]) -> Stats {
    let mut s = Stats {
        count: residual.len() as u64,
        sums: [0; MAX_PARAM + 1],
        width: 0,
    };
    for &r in residual {
        let mut folded = ((r << 1) ^ (r >> 63)) as u64;
        let mut k = 0;
        while folded != 0 && k <= MAX_PARAM {
            s.sums[k] += folded;
            folded >>= 1;
            k += 1;
        }
        if r != 0 {
            s.width = s.width.max(65 - (r ^ (r >> 63)).leading_zeros());
        }
    }
    s
}

fn merge(a: Stats, b: Stats) -> Stats {
    let mut sums = a.sums;
    for (sum, other) in sums.iter_mut().zip(b.sums) {
        *sum += other;
    }
    Stats {
        count: a.count + b.count,
        sums,
        width: a.width.max(b.width),
    }
}

/// Bits for the coding method, partition order and every partition of
/// `level`, and the parameter chosen for each.
fn level_cost(level: &[Stats], five_bit: bool) -> (u64, Vec<Param>) {
    let (field, max_param) = if five_bit { (5, 30) } else { (4, 14) };
    let mut total = 2 + 4;
    let params = level
        .iter()
        .map(|s| {
            let (mut cost, mut param) = (u64::MAX, Param::Rice(0));
            for k in 0..=max_param {
                let rice = s.count * (k as u64 + 1) + s.sums[k];
                if rice < cost {
                    (cost, param) = (rice, Param::Rice(k as u32));
                }
            }
            let escape = 5 + s.count * u64::from(s.width);
            if s.width <= 31 && escape < cost {
                (cost, param) = (escape, Param::Escape(s.width));
            }
            total += field + cost;
            param
        })
        .collect();
    (total, params)
}

impl Plan {
    fn write(&self, w: &mut BitWriter) {
        let kind = match &self.kind {
            Kind::Constant => 0,
            Kind::Verbatim => 1,
            Kind::Fixed { order, .. } => 8 + *order as u64,
        };
        // Padding bit, type, wasted-bits flag, then wasted - 1 in unary.
        w.write(kind << 1 | u64::from(self.wasted > 0), 8);
        if self.wasted > 0 {
            w.write_unary(u64::from(self.wasted) - 1);
        }
        match &self.kind {
            Kind::Constant | Kind::Verbatim => {
                for &v in &self.samples {
                    w.write_signed(v, self.bits);
                }
            }
            Kind::Fixed {
                order,
                residual,
                rice,
            } => {
                for &v in &self.samples[..*order] {
                    w.write_signed(v, self.bits);
                }
                rice.write(w, residual, *order);
            }
        }
    }
}

impl Rice {
    fn write(&self, w: &mut BitWriter, residual: &[i64], order: usize) {
        let (field, escape) = if self.five_bit { (5, 31) } else { (4, 15) };
        w.write(u64::from(self.five_bit), 2);
        w.write(u64::from(self.partition_order), 4);
        let size = (residual.len() + order) >> self.partition_order;
        let mut values = residual.iter();
        for (p, param) in self.params.iter().enumerate() {
            let count = if p == 0 { size - order } else { size };
            match *param {
                Param::Escape(width) => {
                    w.write(escape, field);
                    w.write(u64::from(width), 5);
                    for &v in values.by_ref().take(count) {
                        w.write_signed(v, width);
                    }
                }
                Param::Rice(k) => {
                    w.write(u64::from(k), field);
                    for &v in values.by_ref().take(count) {
                        let folded = ((v << 1) ^ (v >> 63)) as u64;
                        w.write_unary(folded >> k);
                        w.write(folded, k);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use primateria_core::{Audio, AudioBuffer, DecodeContext, Decoder, Limits};

    use super::*;
    use crate::FlacDecoder;

    /// Deterministic xorshift values in `-amplitude..=amplitude`.
    fn noise(len: usize, amplitude: i64, seed: u64) -> Vec<i64> {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x % (2 * amplitude as u64 + 1)) as i64 - amplitude
            })
            .collect()
    }

    fn interleave(chans: &[Vec<i64>]) -> Vec<i64> {
        (0..chans[0].len())
            .flat_map(|i| chans.iter().map(move |chan| chan[i]))
            .collect()
    }

    fn stream(bits: u32, chans: &[Vec<i64>]) -> Vec<u8> {
        let pcm = interleave(chans);
        encode_pcm(48_000, chans.len(), bits, chans[0].len(), |i| pcm[i])
    }

    fn decode(bytes: &[u8]) -> Audio {
        let object = FlacDecoder
            .decode(bytes, &DecodeContext::new(&Limits::default()))
            .unwrap();
        object.as_audio().unwrap().clone()
    }

    fn audio(channels: u16, samples: Samples) -> Object<'static> {
        Object::Audio(Audio::new(
            AudioBuffer::new(48_000, channels, samples).unwrap(),
        ))
    }

    fn encode(object: &Object) -> Result<Vec<u8>> {
        FlacEncoder.encode(object, &EncodeOptions::default())
    }

    /// `bits`-bit `pcm` as the decoder gives it: left-justified, `U8` offset.
    fn justified(bits: u32, pcm: &[i64]) -> Samples {
        let to = |container: u32| pcm.iter().map(move |&v| v << (container - bits));
        match bits {
            ..=8 => Samples::U8(to(8).map(|v| (v + 128) as u8).collect()),
            9..=16 => Samples::I16(to(16).map(|v| v as i16).collect()),
            17..=24 => Samples::I24(to(24).map(|v| v as i32).collect()),
            _ => Samples::I32(to(32).map(|v| v as i32).collect()),
        }
    }

    /// Stereo `bits`-bit noise over two blocks, with both extremes.
    fn full_scale(bits: u32, seed: u64) -> [Vec<i64>; 2] {
        let max = (1i64 << (bits - 1)) - 1;
        let mut left = noise(5000, max, seed);
        let right: Vec<i64> = left.iter().map(|v| v / 3).collect();
        left[0] = -max - 1;
        left[1] = max;
        [left, right]
    }

    /// Mono 24-bit blocks, each made so that one subframe type is the
    /// smallest, with what `kind_of` should say for it.
    fn kind_blocks() -> Vec<(Vec<i64>, &'static str)> {
        let integrate = |v: &[i64]| -> Vec<i64> {
            v.iter()
                .scan(0, |acc, x| {
                    *acc += x;
                    Some(*acc)
                })
                .collect()
        };
        let steps = noise(64, 1, 7);
        let once = integrate(&steps);
        let twice = integrate(&once);
        let thrice = integrate(&twice);
        let four = integrate(&thrice);
        vec![
            (vec![-77; 100], "constant"),
            (noise(64, (1 << 23) - 1, 5), "verbatim"),
            // Flat noise: raw 8-bit escapes beat Rice codes on some partitions.
            (noise(300, 100, 6), "fixed 0 escape"),
            (once, "fixed 1"),
            (twice, "fixed 2"),
            (thrice, "fixed 3"),
            (four, "fixed 4"),
            // Order 2 leaves only zeros: one escape of width 0.
            ((0..4096).map(|i| 1000 - 3 * i).collect(), "fixed 2 escape"),
            (
                noise(1000, 1000, 8).iter().map(|v| v << 5).collect(),
                "fixed 0 escape wasted 5",
            ),
        ]
    }

    fn kind_of(plan: &Plan) -> String {
        let mut name = match &plan.kind {
            Kind::Constant => "constant".to_string(),
            Kind::Verbatim => "verbatim".to_string(),
            Kind::Fixed { order, rice, .. } => {
                let escape = rice.params.iter().any(|p| matches!(p, Param::Escape(_)));
                format!("fixed {order}{}", if escape { " escape" } else { "" })
            }
        };
        if plan.wasted > 0 {
            name += &format!(" wasted {}", plan.wasted);
        }
        name
    }

    /// The blocks of `kind_blocks` as one variable-block-size stream.
    fn variable_stream() -> (Vec<u8>, Vec<i64>) {
        let mut w = BitWriter::default();
        // A STREAMINFO without a total: the decoder reads to the end.
        w.bytes = encode_pcm(48_000, 1, 24, 0, |_| 0);
        let mut pcm = Vec::new();
        for (block, _) in kind_blocks() {
            write_frame(&mut w, &[block.clone()], 24, 48_000, pcm.len() as u64, true);
            pcm.extend(block);
        }
        (w.bytes, pcm)
    }

    #[test]
    fn each_subframe_type_is_picked_when_smallest() {
        for (block, want) in kind_blocks() {
            assert_eq!(kind_of(&plan(&block, 24)), want);
        }
        let ramp = &kind_blocks()[7].0;
        let bytes = stream(24, &[ramp.clone()]);
        assert!(bytes.len() < 80, "{} bytes", bytes.len());
    }

    #[test]
    fn variable_block_sizes_decode() {
        let (bytes, pcm) = variable_stream();
        // Byte 1 of each frame ends in the blocking-strategy bit.
        assert_eq!(bytes[42..44], [0xFF, 0xF9]);
        assert_eq!(decode(&bytes).buffer.samples, justified(24, &pcm));
    }

    #[test]
    fn odd_depths_are_left_justified_into_the_next_container() {
        for bits in [4, 12, 20, 28] {
            let chans = full_scale(bits, u64::from(bits));
            let audio = decode(&stream(bits, &chans));
            assert_eq!(audio.buffer.channels, 2);
            assert_eq!(
                audio.buffer.samples,
                justified(bits, &interleave(&chans)),
                "{bits}"
            );
        }
    }

    #[test]
    fn every_container_round_trips_at_full_scale() {
        for bits in [8, 16, 24, 32] {
            let chans = full_scale(bits, u64::from(bits));
            for channels in [1, 2] {
                let pcm = interleave(&chans[..channels]);
                let object = audio(channels as u16, justified(bits, &pcm));
                let decoded = decode(&encode(&object).unwrap());
                assert_eq!(
                    Object::Audio(decoded),
                    object,
                    "{bits}-bit, {channels} channels"
                );
            }
        }
    }

    #[test]
    fn wasted_bits_cost_nothing() {
        let base = noise(8192, 127, 9);
        let shifted: Vec<i64> = base.iter().map(|v| v << 8).collect();
        assert_eq!(plan(&shifted[..4096], 16).wasted, 8);
        let small = stream(16, &[base]);
        let wasted = stream(16, &[shifted.clone()]);
        assert!(
            wasted.len() <= small.len() + 8,
            "{} vs {}",
            wasted.len(),
            small.len()
        );
        assert_eq!(decode(&wasted).buffer.samples, justified(16, &shifted));
    }

    #[test]
    fn stereo_frames_take_the_smallest_channel_mode() {
        // A ramp costs almost nothing (order 2 leaves zeros); `jitter` is
        // a few bits a sample, `loud` about eleven.
        let ramp: Vec<i64> = (0..4096).map(|i| 1000 - 3 * i).collect();
        let jitter = noise(4096, 1, 10);
        let loud = noise(4096, 1000, 11);
        let add = |x: &[i64], y: &[i64], sign: i64| -> Vec<i64> {
            x.iter().zip(y).map(|(x, y)| x + sign * y).collect()
        };
        let mode = |left: Vec<i64>, right: Vec<i64>, bits| plan_frame(&[left, right], bits).0;
        assert_eq!(mode(ramp.clone(), loud.clone(), 16), 1);
        assert_eq!(mode(ramp.clone(), add(&ramp, &jitter, 1), 16), 8);
        assert_eq!(mode(add(&ramp, &jitter, 1), ramp.clone(), 16), 9);
        assert_eq!(
            mode(add(&ramp, &jitter, 1), add(&ramp, &jitter, -1), 16),
            10
        );
        // A 32-bit side channel would need 33 bits.
        assert_eq!(mode(ramp.clone(), add(&ramp, &jitter, 1), 32), 1);
    }

    #[test]
    fn streaminfo_holds_the_real_sizes_and_count() {
        let chans =
            full_scale(16, 13).map(|chan| chan[..4000].iter().map(|v| v / 64).collect::<Vec<_>>());
        let chans = [chans[0].repeat(3), chans[1].repeat(3)];
        let bytes = stream(16, &chans);
        let sizes: Vec<usize> = (0..chans[0].len())
            .step_by(BLOCK)
            .enumerate()
            .map(|(number, start)| {
                let end = (start + BLOCK).min(chans[0].len());
                let block = [chans[0][start..end].to_vec(), chans[1][start..end].to_vec()];
                let mut w = BitWriter::default();
                write_frame(&mut w, &block, 16, 48_000, number as u64, false);
                w.bytes.len()
            })
            .collect();
        assert_eq!(sizes.len(), 3);
        assert_eq!(bytes.len(), 42 + sizes.iter().sum::<usize>());
        let info = &bytes[8..42];
        let be = |range: std::ops::Range<usize>| {
            info[range]
                .iter()
                .fold(0u64, |acc, &b| acc << 8 | u64::from(b))
        };
        assert_eq!(bytes[4..8], [0x80, 0, 0, 34]);
        assert_eq!((be(0..2), be(2..4)), (4096, 4096));
        let (min, max) = (*sizes.iter().min().unwrap(), *sizes.iter().max().unwrap());
        assert_eq!((be(4..7), be(7..10)), (min as u64, max as u64));
        // Rate 20 bits, channels - 1 3 bits, depth - 1 5 bits, total 36 bits.
        assert_eq!(be(10..18), 48_000 << 44 | 1 << 41 | 15 << 36 | 12_000);
        assert_eq!(info[18..], [0; 16]);
        assert_eq!(
            decode(&bytes).buffer.samples,
            justified(16, &interleave(&chans))
        );
    }

    #[test]
    fn empty_audio_round_trips() {
        let object = audio(2, Samples::I16(Vec::new()));
        let bytes = encode(&object).unwrap();
        assert_eq!(bytes.len(), 42);
        assert_eq!(Object::Audio(decode(&bytes)), object);
    }

    #[test]
    fn what_flac_cannot_hold_is_an_error() {
        let nine = audio(9, Samples::I16(vec![0; 9]));
        assert!(matches!(
            encode(&nine),
            Err(Error::UnsupportedFeature("flac: more than 8 channels"))
        ));
        let try_encode = |buffer: &AudioBuffer| encode(&Object::Audio(Audio::new(buffer.clone())));
        let mut buffer = AudioBuffer::new(1 << 20, 1, Samples::I16(vec![0; 4])).unwrap();
        assert!(matches!(
            try_encode(&buffer),
            Err(Error::UnsupportedFeature(
                "flac: sample rate above 1048575 Hz"
            ))
        ));
        buffer.sample_rate = (1 << 20) - 1;
        assert!(try_encode(&buffer).is_ok());
        // The buffer's fields are public, so they are checked again.
        buffer.channels = 0;
        assert!(matches!(
            try_encode(&buffer),
            Err(Error::Corrupt("audio: zero channels"))
        ));
        buffer.channels = 3;
        assert!(matches!(
            try_encode(&buffer),
            Err(Error::Corrupt("audio: samples not a multiple of channels"))
        ));
        buffer.channels = 1;
        buffer.samples = Samples::I24(vec![1 << 23]);
        assert!(matches!(
            try_encode(&buffer),
            Err(Error::Corrupt("audio: 24-bit sample out of range"))
        ));
        buffer.sample_rate = 0;
        assert!(matches!(
            try_encode(&buffer),
            Err(Error::Corrupt("audio: zero sample rate"))
        ));
    }

    /// Writes the synthetic streams and the PCM ffmpeg should decode them to
    /// (`<name>.<ffmpeg raw format>`) into `$PRIMATERIA_FLAC_DUMP`.
    #[test]
    #[ignore]
    fn dump_synthetic_streams_for_ffmpeg() {
        let dir = std::env::var("PRIMATERIA_FLAC_DUMP").expect("set PRIMATERIA_FLAC_DUMP");
        let raw = |samples: &Samples| -> (&str, Vec<u8>) {
            match samples {
                Samples::U8(s) => ("u8", s.clone()),
                Samples::I16(s) => ("s16le", s.iter().flat_map(|v| v.to_le_bytes()).collect()),
                Samples::I24(s) => (
                    "s24le",
                    s.iter()
                        .flat_map(|v| v.to_le_bytes()[..3].to_vec())
                        .collect(),
                ),
                Samples::I32(s) => ("s32le", s.iter().flat_map(|v| v.to_le_bytes()).collect()),
                _ => unreachable!(),
            }
        };
        let write = |name: String, bytes: Vec<u8>, samples: Samples| {
            let (format, pcm) = raw(&samples);
            std::fs::write(format!("{dir}/{name}.flac"), bytes).unwrap();
            std::fs::write(format!("{dir}/{name}.{format}"), pcm).unwrap();
        };
        let (bytes, pcm) = variable_stream();
        write("synth-variable-kinds".into(), bytes, justified(24, &pcm));
        for bits in [4, 8, 12, 16, 20, 24, 28, 32] {
            let chans = full_scale(bits, u64::from(bits));
            let samples = justified(bits, &interleave(&chans));
            write(format!("synth-depth{bits}"), stream(bits, &chans), samples);
        }
        let shifted: Vec<i64> = noise(8192, 127, 9).iter().map(|v| v << 8).collect();
        write(
            "synth-wasted".into(),
            stream(16, &[shifted.clone()]),
            justified(16, &shifted),
        );
    }
}
