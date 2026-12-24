//! FLAC decoder (RFC 9639): STREAMINFO, then frames read back to back.

use primateria_core::{
    tags, Audio, AudioBuffer, DecodeContext, Decoder, Error, Limits, Object, Result, Samples,
};

use crate::bits::{crc16, crc8, BitReader};

pub(crate) const MAGIC: &[u8; 4] = b"fLaC";

/// Block sizes of frame-header codes 1..=5 and 8..=15; 0 is reserved and 6/7
/// are stored after the header.
pub(crate) fn block_size_of(code: u64) -> Option<u32> {
    match code {
        1 => Some(192),
        2..=5 => Some(576 << (code - 2)),
        8..=15 => Some(256 << (code - 8)),
        _ => None,
    }
}

/// Sample rates of frame-header codes 1..=11.
pub(crate) const RATES: [u32; 11] = [
    88_200, 176_400, 192_000, 8_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 96_000,
];

/// Bits per sample of frame-header codes 1..=7; code 3 is reserved.
pub(crate) const DEPTHS: [u32; 7] = [8, 12, 0, 16, 20, 24, 32];

/// The fixed predictors of orders 0..=4 as coefficients of x[i-1], x[i-2]...
pub(crate) const FIXED: [&[i64]; 5] = [&[], &[1], &[2, -1], &[3, -3, 1], &[4, -6, 4, -1]];

const STREAMINFO_LEN: usize = 34;
const TRUNCATED_METADATA: Error = Error::Corrupt("flac: truncated metadata");

/// Decodes native FLAC into interleaved integer samples. Depths are
/// left-justified into the next container: up to 8 bits gives `U8` (shifted,
/// then offset by 128), 9 to 16 `I16`, 17 to 24 `I24` and 25 to 32 `I32`.
///
/// Of the metadata blocks after STREAMINFO, only the tags are kept. A non-zero STREAMINFO
/// total stops decoding there and ignores what follows; a zero total means
/// unknown, and every byte up to the end must then be a frame.
///
/// Errors (all `Corrupt` unless noted): no `fLaC`, a missing or short
/// STREAMINFO, truncated data, a lost frame sync, reserved codes, a frame
/// whose channels or depth differ from STREAMINFO, header CRC-8 or frame
/// CRC-16 mismatches, samples outside their depth; core's `check_input_len`
/// and `check_audio_samples` (`LimitExceeded`), and `AudioBuffer::new`'s.
#[derive(Debug, Default, Clone, Copy)]
pub struct FlacDecoder;

struct StreamInfo {
    sample_rate: u32,
    channels: u16,
    bits: u32,
    /// Samples per channel; 0 means unknown.
    total: u64,
    /// From the metadata blocks after it.
    tags: Vec<(String, String)>,
}

impl Decoder for FlacDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let (info, frames) = parse_metadata(input)?;
        let channels = u64::from(info.channels);
        if info.total > 0 {
            limits.check_audio_samples(info.total * channels)?;
        }
        // shortcut: MD5 of decoded audio not verified, add when a caller needs integrity checks
        let bits = info.bits;
        let frames = &input[frames..];
        let samples = match bits {
            0..=8 => Samples::U8(
                Stream::new(frames, &info, limits)
                    .decode(|v: i32| ((v << (8 - bits)) + 128) as u8)?,
            ),
            9..=16 => Samples::I16(
                Stream::new(frames, &info, limits).decode(|v: i32| (v << (16 - bits)) as i16)?,
            ),
            17..=24 => {
                Samples::I24(Stream::new(frames, &info, limits).decode(|v: i32| v << (24 - bits))?)
            }
            25..=31 => {
                Samples::I32(Stream::new(frames, &info, limits).decode(|v: i32| v << (32 - bits))?)
            }
            // The side channel of 32-bit audio has 33 bits.
            _ => Samples::I32(Stream::new(frames, &info, limits).decode(|v: i64| v as i32)?),
        };
        let buffer = AudioBuffer::new(info.sample_rate, info.channels, samples)?;
        let mut audio = Audio::new(buffer);
        audio.meta.tags = info.tags;
        Ok(Object::Audio(audio))
    }
}

/// STREAMINFO with the tags, and the offset of the first frame.
fn parse_metadata(input: &[u8]) -> Result<(StreamInfo, usize)> {
    if !input.starts_with(MAGIC) {
        return Err(Error::Corrupt("flac: missing fLaC marker"));
    }
    let mut at = MAGIC.len();
    let mut info: Option<StreamInfo> = None;
    loop {
        let header = input.get(at..at + 4).ok_or(TRUNCATED_METADATA)?;
        let last = header[0] & 0x80 != 0;
        let kind = header[0] & 0x7F;
        let len = u32::from_be_bytes([0, header[1], header[2], header[3]]) as usize;
        let body = input.get(at + 4..at + 4 + len).ok_or(TRUNCATED_METADATA)?;
        match &mut info {
            None => {
                if kind != 0 {
                    return Err(Error::Corrupt("flac: STREAMINFO is not the first block"));
                }
                if len != STREAMINFO_LEN {
                    return Err(Error::Corrupt("flac: STREAMINFO length is not 34"));
                }
                info = Some(parse_streaminfo(body)?);
            }
            Some(info) if kind == 4 => info.tags = tags::from_vorbis(body),
            Some(_) => {}
        }
        at += 4 + len;
        if last {
            break;
        }
    }
    Ok((info.ok_or(TRUNCATED_METADATA)?, at))
}

fn parse_streaminfo(body: &[u8]) -> Result<StreamInfo> {
    // Skips the block and frame size bounds: frames carry their own sizes.
    let mut r = BitReader::new(&body[10..]);
    let sample_rate = r.read(20)? as u32;
    let channels = r.read(3)? as u16 + 1;
    let bits = r.read(5)? as u32 + 1;
    let total = r.read(36)?;
    Ok(StreamInfo {
        sample_rate,
        channels,
        bits,
        total,
        tags: Vec::new(),
    })
}

/// A channel sample: `i32`, or `i64` where 32-bit audio needs 33 bits.
trait Sample: Copy + From<i32> + Into<i64> {
    /// `v`, which the caller has checked fits.
    fn from_i64(v: i64) -> Self;
}

impl Sample for i32 {
    fn from_i64(v: i64) -> Self {
        v as i32
    }
}

impl Sample for i64 {
    fn from_i64(v: i64) -> Self {
        v
    }
}

struct Stream<'a, 'b, S> {
    reader: BitReader<'a>,
    info: &'b StreamInfo,
    limits: &'b Limits,
    /// One block of one channel each, reused across frames.
    chans: Vec<Vec<S>>,
}

impl<'a, 'b, S: Sample> Stream<'a, 'b, S> {
    fn new(frames: &'a [u8], info: &'b StreamInfo, limits: &'b Limits) -> Self {
        Stream {
            reader: BitReader::new(frames),
            info,
            limits,
            chans: vec![Vec::new(); usize::from(info.channels)],
        }
    }

    /// Every frame up to the STREAMINFO total (or the end when it is 0),
    /// interleaved through `convert`.
    fn decode<T: Copy + Default>(mut self, convert: impl Fn(S) -> T) -> Result<Vec<T>> {
        let total = self.info.total;
        let channels = u64::from(self.info.channels);
        // Grows with decoded frames, so a STREAMINFO total the input does not
        // back costs no memory.
        let mut out = Vec::new();
        let mut done = 0u64;
        loop {
            if (total > 0 && done >= total) || (total == 0 && self.reader.at_end()) {
                return Ok(out);
            }
            let block = u64::from(self.frame()?);
            let take = if total > 0 {
                block.min(total - done)
            } else {
                block
            };
            self.limits.check_audio_samples((done + take) * channels)?;
            let start = out.len();
            if let [a, b] = &self.chans[..] {
                out.resize(start + 2 * take as usize, T::default());
                let pairs = out[start..].as_chunks_mut::<2>().0;
                for (pair, (&a, &b)) in pairs.iter_mut().zip(a.iter().zip(b)) {
                    *pair = [convert(a), convert(b)];
                }
            } else {
                out.reserve((take * channels) as usize);
                for i in 0..take as usize {
                    out.extend(self.chans.iter().map(|chan| convert(chan[i])));
                }
            }
            done += take;
        }
    }

    /// Decodes one frame into `chans`; returns its block size.
    fn frame(&mut self) -> Result<u32> {
        let r = &mut self.reader;
        let data = r.data();
        let start = r.byte_pos();
        // 14 sync bits and a reserved 0.
        if r.read(15)? != 0x7FFC {
            return Err(Error::Corrupt("flac: frame sync not found"));
        }
        // Blocking strategy: it only says whether the coded number below
        // counts frames or samples, and neither is needed here.
        r.read(1)?;
        let block_code = r.read(4)?;
        let rate_code = r.read(4)?;
        let assignment = r.read(4)?;
        let depth_code = r.read(3)?;
        if r.read(1)? != 0 {
            return Err(Error::Corrupt("flac: reserved frame header bit set"));
        }
        skip_coded_number(r)?;
        let block = match block_code {
            6 => r.read(8)? as u32 + 1,
            7 => r.read(16)? as u32 + 1,
            code => block_size_of(code).ok_or(Error::Corrupt("flac: reserved block size code"))?,
        };
        match rate_code {
            12 => {
                r.read(8)?;
            }
            13 | 14 => {
                r.read(16)?;
            }
            15 => return Err(Error::Corrupt("flac: reserved sample rate code")),
            _ => {}
        }
        let header_end = r.byte_pos();
        if r.read(8)? as u8 != crc8(&data[start..header_end]) {
            return Err(Error::Corrupt("flac: frame header CRC mismatch"));
        }

        let bits = match depth_code {
            0 => self.info.bits,
            code => match DEPTHS[code as usize - 1] {
                0 => return Err(Error::Corrupt("flac: reserved bit depth code")),
                bits => bits,
            },
        };
        if bits != self.info.bits {
            return Err(Error::Corrupt("flac: frame depth differs from STREAMINFO"));
        }
        let channels = match assignment {
            0..=7 => assignment as usize + 1,
            8..=10 => 2,
            _ => return Err(Error::Corrupt("flac: reserved channel assignment")),
        };
        if channels != self.chans.len() {
            return Err(Error::Corrupt(
                "flac: frame channels differ from STREAMINFO",
            ));
        }
        for (c, chan) in self.chans.iter_mut().enumerate() {
            // The side channel carries one extra bit.
            let side = matches!((assignment, c), (8, 1) | (9, 0) | (10, 1));
            subframe(r, bits + u32::from(side), block as usize, chan)?;
        }
        r.align();
        let frame_end = r.byte_pos();
        if r.read(16)? as u16 != crc16(&data[start..frame_end]) {
            return Err(Error::Corrupt("flac: frame CRC mismatch"));
        }

        let (min, max) = range(bits);
        let out_of_range = Error::Corrupt("flac: sample out of range");
        if let [a, b] = &mut self.chans[..] {
            for (a, b) in a.iter_mut().zip(b.iter_mut()) {
                // In i64: the side channel has one more bit than `S` may hold.
                let (x, y) = ((*a).into(), (*b).into());
                let (x, y) = match assignment {
                    8 => (x, x - y),
                    9 => (x + y, y),
                    10 => {
                        let mid = (x << 1) | (y & 1);
                        ((mid + y) >> 1, (mid - y) >> 1)
                    }
                    _ => break,
                };
                if x < min || x > max || y < min || y > max {
                    return Err(out_of_range);
                }
                (*a, *b) = (S::from_i64(x), S::from_i64(y));
            }
        }
        if self.chans.iter().any(|chan| {
            chan.iter().any(|&v| {
                let v: i64 = v.into();
                v < min || v > max
            })
        }) {
            return Err(out_of_range);
        }
        Ok(block)
    }
}

/// The signed range of `bits`-bit samples, `1 <= bits <= 33`.
fn range(bits: u32) -> (i64, i64) {
    (-(1 << (bits - 1)), (1 << (bits - 1)) - 1)
}

/// Checks the UTF-8-style frame or sample number, 1 to 7 bytes.
fn skip_coded_number(r: &mut BitReader<'_>) -> Result<()> {
    let bad = Error::Corrupt("flac: bad coded frame number");
    let first = r.read(8)? as u8;
    let len = match first.leading_ones() {
        0 => 1,
        2..=7 => first.leading_ones(),
        _ => return Err(bad),
    };
    for _ in 1..len {
        if r.read(8)? as u8 & 0xC0 != 0x80 {
            return Err(bad);
        }
    }
    Ok(())
}

/// Decodes one subframe of `bits`-bit samples into `out`.
fn subframe<S: Sample>(
    r: &mut BitReader<'_>,
    bits: u32,
    block: usize,
    out: &mut Vec<S>,
) -> Result<()> {
    out.clear();
    if r.read(1)? != 0 {
        return Err(Error::Corrupt("flac: subframe padding bit set"));
    }
    let kind = r.read(6)?;
    let wasted = if r.read(1)? == 1 {
        r.read_unary(bits, "flac: too many wasted bits")? + 1
    } else {
        0
    };
    if wasted >= bits {
        return Err(Error::Corrupt("flac: too many wasted bits"));
    }
    let bits = bits - wasted;
    match kind {
        0 => out.resize(block, S::from_i64(r.read_signed(bits)?)),
        1 => {
            for _ in 0..block {
                out.push(S::from_i64(r.read_signed(bits)?));
            }
        }
        8..=12 => predicted(r, bits, block, FIXED[kind as usize - 8], 0, out)?,
        32..=63 => {
            let order = kind as usize - 31;
            warmup(r, bits, block, order, out)?;
            let precision = r.read(4)? as u32 + 1;
            if precision == 16 {
                return Err(Error::Corrupt("flac: reserved LPC precision"));
            }
            let shift = r.read_signed(5)?;
            if shift < 0 {
                return Err(Error::Corrupt("flac: negative LPC shift"));
            }
            let mut coefs = [0i64; 32];
            for coef in &mut coefs[..order] {
                *coef = r.read_signed(precision)?;
            }
            restore(r, bits, block, &coefs[..order], shift as u32, out)?;
        }
        _ => return Err(Error::Corrupt("flac: reserved subframe type")),
    }
    if wasted > 0 {
        out.iter_mut()
            .for_each(|v| *v = S::from_i64((*v).into() << wasted));
    }
    Ok(())
}

fn predicted<S: Sample>(
    r: &mut BitReader<'_>,
    bits: u32,
    block: usize,
    coefs: &[i64],
    shift: u32,
    out: &mut Vec<S>,
) -> Result<()> {
    warmup(r, bits, block, coefs.len(), out)?;
    restore(r, bits, block, coefs, shift, out)
}

fn warmup<S: Sample>(
    r: &mut BitReader<'_>,
    bits: u32,
    block: usize,
    order: usize,
    out: &mut Vec<S>,
) -> Result<()> {
    if order > block {
        return Err(Error::Corrupt("flac: predictor order exceeds block size"));
    }
    for _ in 0..order {
        out.push(S::from_i64(r.read_signed(bits)?));
    }
    Ok(())
}

/// Reads the residual after the warm-up samples in `out` and adds the
/// prediction to each value. Samples stay within `bits` (at most 33), so with
/// coefficients of at most 15 bits and 32 taps no sum overflows an `i64`.
fn restore<S: Sample>(
    r: &mut BitReader<'_>,
    bits: u32,
    block: usize,
    coefs: &[i64],
    shift: u32,
    out: &mut Vec<S>,
) -> Result<()> {
    residual(r, block, coefs.len(), out)?;
    let (min, max) = range(bits);
    let order = coefs.len();
    for i in order..block {
        // An index loop: iterator adapters dominate the debug-build tests.
        let history = &out[i - order..i];
        let (mut prediction, mut j) = (0i64, 0);
        while j < order {
            prediction += coefs[j] * history[order - 1 - j].into();
            j += 1;
        }
        let value = out[i].into() + (prediction >> shift);
        if !(min..=max).contains(&value) {
            return Err(Error::Corrupt("flac: sample out of range"));
        }
        out[i] = S::from_i64(value);
    }
    Ok(())
}

/// Appends the `block - order` residual values: Rice partitions with 4- or
/// 5-bit parameters, where the all-ones parameter escapes to fixed-width
/// values. Residuals fit an `i32`.
fn residual<S: Sample>(
    r: &mut BitReader<'_>,
    block: usize,
    order: usize,
    out: &mut Vec<S>,
) -> Result<()> {
    let (param_bits, escape) = match r.read(2)? {
        0 => (4, 15),
        1 => (5, 31),
        _ => return Err(Error::Corrupt("flac: reserved residual coding method")),
    };
    let partition_order = r.read(4)?;
    let size = block >> partition_order;
    if size << partition_order != block {
        return Err(Error::Corrupt(
            "flac: block size not divisible into partitions",
        ));
    }
    if size < order {
        return Err(Error::Corrupt(
            "flac: partition shorter than predictor order",
        ));
    }
    for partition in 0..1usize << partition_order {
        let count = if partition == 0 { size - order } else { size };
        let param = r.read(param_bits)? as u32;
        if param == escape {
            let width = r.read(5)? as u32;
            for _ in 0..count {
                out.push(S::from_i64(r.read_signed(width)?));
            }
            continue;
        }
        r.read_rice(param, count, "flac: residual out of range", |v| {
            out.push(S::from(v));
        })?;
    }
    Ok(())
}
