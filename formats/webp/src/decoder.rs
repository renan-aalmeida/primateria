use primateria_core::{
    exif, Canvas, DecodeContext, Decoder, Dispose, Error, Frame, Image, ImageBuffer, Limits,
    Object, PixelFormat, Result,
};

use crate::bitreader::BitReader;
use crate::container::{self, Anmf, Bitstream, ChunkIter};
use crate::huffman::{read_huffman_code, HuffmanCode};
use crate::transforms::{accumulate_palette, ArgbImage, Transform};
use crate::{alpha, vp8};

pub(crate) const VP8L_SIGNATURE: u8 = 0x2f;
/// Defensive cap on meta-prefix groups.
pub(crate) const MAX_HUFFMAN_GROUPS: usize = 8192;

#[derive(Debug, Default, Clone, Copy)]
pub struct WebpDecoder;

impl Decoder for WebpDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let container = container::parse(input)?;
        let mut image = match container.bitstream {
            Bitstream::Animation { plays, frames } => {
                let canvas = container
                    .canvas
                    .ok_or(Error::Corrupt("webp: animation without a canvas"))?;
                decode_animation(canvas, plays, frames, ctx)?
            }
            still => {
                let buffer = decode_still(still, limits)?;
                let size = (buffer.width, buffer.height);
                if container.canvas.is_some_and(|canvas| canvas != size) {
                    return Err(Error::Corrupt("webp: canvas size mismatch"));
                }
                Image::new(buffer)
            }
        };
        image.meta.icc = container.icc.map(<[u8]>::to_vec);
        if let Some(blob) = container.exif {
            image.meta.orientation = exif::orientation(blob);
            image.meta.exif = Some(blob.to_vec());
        }
        Ok(Object::Image(image))
    }
}

fn decode_still(bitstream: Bitstream<'_>, limits: &Limits) -> Result<ImageBuffer> {
    let (width, height, bytes) = match bitstream {
        Bitstream::Lossless(stream) => decode_lossless(stream, limits)?,
        Bitstream::Lossy { vp8, alpha } => {
            let frame = vp8::decode(vp8, limits)?;
            let mut rgba = frame.to_rgba();
            if let Some(chunk) = alpha {
                alpha::apply(chunk, frame.width, frame.height, limits, &mut rgba)?;
            }
            (frame.width, frame.height, rgba)
        }
        Bitstream::Animation { .. } => return Err(Error::Corrupt("webp: missing image chunk")),
    };
    ImageBuffer::rgba8(width, height, bytes)
}

/// The pictures of the `ANMF` chunks in `frames`. One that cannot be read, after the first,
/// ends the animation and sets `Image::more`.
fn decode_animation(
    (width, height): (u32, u32),
    plays: u32,
    frames: &[u8],
    ctx: &DecodeContext<'_>,
) -> Result<Image> {
    let limits = ctx.limits();
    let mut canvas = Canvas::new(width, height, limits)?;
    let mut draw = |data: &[u8]| {
        let frame = Anmf::parse(data)?;
        let buffer = decode_still(frame.bitstream, limits)?;
        if (buffer.width, buffer.height) != (frame.width, frame.height) {
            return Err(Error::Corrupt("webp: frame size mismatch"));
        }
        let dispose = match frame.clears {
            true => Dispose::Clear,
            false => Dispose::Keep,
        };
        let (over, picture) = (
            frame.over,
            Frame {
                x: frame.x,
                y: frame.y,
                delay: frame.delay,
                buffer,
            },
        );
        canvas.draw(picture, over, dispose)
    };
    let mut more = false;
    let chunks = ChunkIter::new(frames).map_while(Result::ok);
    for (at, chunk) in chunks.filter(|c| c.fourcc == *b"ANMF").enumerate() {
        if at > 0 && ctx.stops_at_first() {
            more = true;
            break;
        }
        match draw(chunk.data) {
            Ok(()) => {}
            Err(Error::Corrupt(_) | Error::UnsupportedFeature(_)) if at > 0 => {
                more = true;
                break;
            }
            Err(error) => return Err(error),
        }
    }
    let mut image = canvas.finish(plays)?;
    image.more = more;
    Ok(image)
}

/// A `VP8L` chunk payload to RGBA bytes.
fn decode_lossless(stream: &[u8], limits: &Limits) -> Result<(u32, u32, Vec<u8>)> {
    let mut br = BitReader::new(stream);
    let header = read_header(&mut br)?;
    limits.check_dimensions(header.width, header.height)?;
    let image = decode_image_stream(
        &mut br,
        header.width,
        header.height,
        limits,
        StreamLevel::Main,
    )?;

    let capacity = ImageBuffer::expected_len(image.width, image.height, PixelFormat::Rgba8)
        .ok_or(Error::Corrupt("webp: image too large"))?;
    let mut bytes = Vec::with_capacity(capacity);
    for pixel in &image.pixels {
        bytes.push((pixel >> 16) as u8);
        bytes.push((pixel >> 8) as u8);
        bytes.push(*pixel as u8);
        bytes.push((pixel >> 24) as u8);
    }
    Ok((image.width, image.height, bytes))
}

#[derive(Debug, Clone)]
pub(crate) struct ColorCache {
    bits: u8,
    entries: Vec<u32>,
}

impl ColorCache {
    pub(crate) fn new(bits: u8) -> Self {
        let len = 1usize << bits;
        ColorCache {
            bits,
            entries: vec![0u32; len],
        }
    }

    pub(crate) fn len(&self) -> usize {
        1usize << self.bits
    }

    pub(crate) fn insert(&mut self, argb: u32) {
        let index = self.index(argb);
        if let Some(slot) = self.entries.get_mut(index) {
            *slot = argb;
        }
    }

    /// Cache slot the decoder would use for `argb`.
    pub(crate) fn index(&self, argb: u32) -> usize {
        (0x1e35_a7bd_u32.wrapping_mul(argb) >> (32 - u32::from(self.bits))) as usize
    }

    pub(crate) fn lookup(&self, index: usize) -> u32 {
        self.entries.get(index).copied().unwrap_or(0)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct HuffmanGroup {
    pub green: HuffmanCode,
    pub red: HuffmanCode,
    pub blue: HuffmanCode,
    pub alpha: HuffmanCode,
    pub distance: HuffmanCode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamLevel {
    Main,
    Sub,
}

/// Bitstream header (signature already consumed by `read_header`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Vp8lHeader {
    pub width: u32,
    pub height: u32,
}

/// Reads signature 0x2f, 14-bit width-1, 14-bit height-1, 1-bit alpha_is_used, 3-bit version.
pub(crate) fn read_header(br: &mut BitReader<'_>) -> Result<Vp8lHeader> {
    let signature = br.read_bits(8)?;
    if signature != u32::from(VP8L_SIGNATURE) {
        return Err(Error::Corrupt("webp: bad vp8l signature"));
    }
    let width = br.read_bits(14)? + 1;
    let height = br.read_bits(14)? + 1;
    let _alpha_is_used = br.read_bits(1)?;
    let version = br.read_bits(3)?;
    if version != 0 {
        return Err(Error::Corrupt("webp: unsupported vp8l version"));
    }
    Ok(Vp8lHeader { width, height })
}

/// `prefix_code < 4` ⇒ `prefix_code + 1`; else length/distance prefix decoding.
pub(crate) fn read_prefix_value(br: &mut BitReader<'_>, prefix_code: u32) -> Result<u32> {
    if prefix_code < 4 {
        return Ok(prefix_code + 1);
    }
    let extra_bits = (prefix_code - 2) >> 1;
    let offset = (2 + (prefix_code & 1)) << extra_bits;
    Ok(offset + br.read_bits(extra_bits)? + 1)
}

/// Inverse of `read_prefix_value` for `1 <= value <= 1_048_576`:
/// the prefix code, how many extra bits follow it, and their value.
pub(crate) fn prefix_code_for(value: u32) -> (u32, u32, u32) {
    if value <= 4 {
        return (value.saturating_sub(1), 0, 0);
    }
    let floor_log2 = u32::BITS - 1 - (value - 1).leading_zeros();
    let extra_bits = floor_log2 - 1;
    let block_start = (1u32 << (extra_bits + 1)) + 1;
    let offset = value - block_start;
    let half = 1u32 << extra_bits;
    if offset < half {
        (2 * extra_bits + 2, extra_bits, offset)
    } else {
        (2 * extra_bits + 3, extra_bits, offset - half)
    }
}

/// `distance_code > 120` ⇒ `distance_code - 120`; else table lookup.
pub(crate) fn distance_to_pixels(width: u32, distance_code: u32) -> Result<usize> {
    if distance_code > 120 {
        return Ok((distance_code - 120) as usize);
    }
    if distance_code == 0 {
        return Err(Error::Corrupt("webp: zero distance code"));
    }
    let (xi, yi) = DISTANCE_MAP[(distance_code - 1) as usize];
    let distance = i64::from(xi) + i64::from(yi) * i64::from(width);
    Ok(distance.max(1) as usize)
}

/// Precomputed distance-to-code table for the first 120 distance codes.
///
/// Built once per tokenizer instead of scanning all 120 codes for every copy
/// token. Only distances 1..=120 are kept; larger distances use the direct code
/// `d + 120` (all table distances above 120 are legal as direct codes too).
pub(crate) struct DistanceCodes {
    small: [Option<u32>; 121],
}

impl DistanceCodes {
    pub(crate) fn new(width: u32) -> Self {
        let mut small = [None; 121];
        for code in 1..=120u32 {
            if let Ok(distance) = distance_to_pixels(width, code) {
                if let Some(slot) = small.get_mut(distance) {
                    if slot.is_none() {
                        *slot = Some(code);
                    }
                }
            }
        }
        DistanceCodes { small }
    }

    pub(crate) fn code_for(&self, distance: usize) -> Option<u32> {
        if distance == 0 {
            return None;
        }
        if let Some(Some(code)) = self.small.get(distance) {
            return Some(*code);
        }
        if distance <= 1_048_456 {
            Some(distance as u32 + 120)
        } else {
            None
        }
    }
}

/// Test-only reference for `DistanceCodes`: the first distance code 1..=120 that
/// maps to `distance`, else the direct code `distance + 120`. `None` above
/// 1 048 456, the largest direct distance the 40-symbol alphabet can express.
#[cfg(test)]
pub(crate) fn distance_code_for(width: u32, distance: usize) -> Option<u32> {
    if distance == 0 {
        return None;
    }
    if distance <= 120 {
        for code in 1..=120u32 {
            if matches!(distance_to_pixels(width, code), Ok(mapped) if mapped == distance) {
                return Some(code);
            }
        }
    }
    if distance <= 1_048_456 {
        Some(distance as u32 + 120)
    } else {
        None
    }
}

pub(crate) fn div_round_up(value: u32, divisor: u32) -> u32 {
    value.div_ceil(divisor)
}

/// Reads `color-cache-info`, the meta-prefix decision (Main only), the Huffman groups and
/// the LZ77-coded pixels, then applies the inverse transforms (Main only, in reverse order).
pub(crate) fn decode_image_stream(
    br: &mut BitReader<'_>,
    width: u32,
    height: u32,
    limits: &Limits,
    level: StreamLevel,
) -> Result<ArgbImage> {
    limits.check_dimensions(width, height)?;

    let mut width = width;
    let mut transforms: Vec<Transform> = Vec::new();

    if level == StreamLevel::Main {
        let mut seen = [false; 4];
        while br.read_bits(1)? == 1 {
            let transform_type = br.read_bits(2)?;
            let seen_slot = seen
                .get_mut(transform_type as usize)
                .ok_or(Error::Corrupt("webp: invalid transform type"))?;
            if *seen_slot {
                return Err(Error::Corrupt("webp: duplicate transform"));
            }
            *seen_slot = true;

            match transform_type {
                0 | 1 => {
                    let size_bits = br.read_bits(3)? + 2;
                    let sub_width = div_round_up(width, 1 << size_bits);
                    let sub_height = div_round_up(height, 1 << size_bits);
                    let sub =
                        decode_image_stream(br, sub_width, sub_height, limits, StreamLevel::Sub)?;
                    if transform_type == 0 {
                        transforms.push(Transform::Predictor {
                            size_bits,
                            width,
                            height,
                            sub,
                        });
                    } else {
                        transforms.push(Transform::CrossColor {
                            size_bits,
                            width,
                            height,
                            sub,
                        });
                    }
                }
                2 => transforms.push(Transform::SubtractGreen { width }),
                _ => {
                    let table_size = br.read_bits(8)? + 1;
                    let table = decode_image_stream(br, table_size, 1, limits, StreamLevel::Sub)?;
                    let palette = accumulate_palette(&table.pixels);
                    let width_bits = if table_size <= 2 {
                        3
                    } else if table_size <= 4 {
                        2
                    } else if table_size <= 16 {
                        1
                    } else {
                        0
                    };
                    transforms.push(Transform::ColorIndexing {
                        width_bits,
                        width,
                        height,
                        palette,
                    });
                    width = div_round_up(width, 1 << width_bits);
                }
            }
        }
    }

    let mut cache = if br.read_bits(1)? == 1 {
        let bits = br.read_bits(4)? as u8;
        if !(1..=11).contains(&bits) {
            return Err(Error::Corrupt("webp: invalid color cache size"));
        }
        Some(ColorCache::new(bits))
    } else {
        None
    };
    let cache_size = cache.as_ref().map_or(0, ColorCache::len);

    let (groups, entropy, prefix_bits) =
        read_huffman_groups(br, width, height, cache_size, limits, level)?;
    let mut pixels = decode_pixels(
        br,
        width,
        height,
        &groups,
        entropy.as_ref(),
        prefix_bits,
        &mut cache,
    )?;

    let mut out_width = width;
    if level == StreamLevel::Main {
        for transform in transforms.into_iter().rev() {
            let (expanded, previous_width) = transform.inverse(pixels)?;
            pixels = expanded;
            out_width = previous_width;
        }
        if pixels.len() != out_width as usize * height as usize {
            return Err(Error::Corrupt("webp: image size mismatch"));
        }
    }

    Ok(ArgbImage {
        width: out_width,
        height,
        pixels,
    })
}

fn read_huffman_groups(
    br: &mut BitReader<'_>,
    width: u32,
    height: u32,
    cache_size: usize,
    limits: &Limits,
    level: StreamLevel,
) -> Result<(Vec<HuffmanGroup>, Option<ArgbImage>, u32)> {
    let green_alphabet = 256 + 24 + cache_size;

    let (entropy, prefix_bits, group_count) = if level == StreamLevel::Main && br.read_bits(1)? == 1
    {
        let prefix_bits = br.read_bits(3)? + 2;
        let entropy_width = div_round_up(width, 1 << prefix_bits);
        let entropy_height = div_round_up(height, 1 << prefix_bits);
        let entropy =
            decode_image_stream(br, entropy_width, entropy_height, limits, StreamLevel::Sub)?;
        let mut max_group = 0u32;
        for pixel in &entropy.pixels {
            let group = (pixel >> 8) & 0xffff;
            if group > max_group {
                max_group = group;
            }
        }
        let group_count = max_group + 1;
        if group_count as usize > MAX_HUFFMAN_GROUPS {
            return Err(Error::LimitExceeded("webp: huffman groups"));
        }
        (Some(entropy), prefix_bits, group_count)
    } else {
        (None, 0, 1)
    };

    let mut groups = Vec::with_capacity(group_count as usize);
    for _ in 0..group_count {
        let green = read_huffman_code(br, green_alphabet)?;
        let red = read_huffman_code(br, 256)?;
        let blue = read_huffman_code(br, 256)?;
        let alpha = read_huffman_code(br, 256)?;
        let distance = read_huffman_code(br, 40)?;
        groups.push(HuffmanGroup {
            green,
            red,
            blue,
            alpha,
            distance,
        });
    }
    Ok((groups, entropy, prefix_bits))
}

fn decode_pixels(
    br: &mut BitReader<'_>,
    width: u32,
    height: u32,
    groups: &[HuffmanGroup],
    entropy: Option<&ArgbImage>,
    prefix_bits: u32,
    cache: &mut Option<ColorCache>,
) -> Result<Vec<u32>> {
    let total = usize::try_from(u64::from(width) * u64::from(height))
        .map_err(|_| Error::Corrupt("webp: image too large"))?;
    let mut pixels = vec![0u32; total];
    let mut i = 0usize;

    while i < total {
        let group = match entropy {
            Some(entropy) => {
                let x = (i % width as usize) as u32;
                let y = (i / width as usize) as u32;
                let pos = (y >> prefix_bits) as usize * entropy.width as usize
                    + (x >> prefix_bits) as usize;
                let entry = entropy
                    .pixels
                    .get(pos)
                    .ok_or(Error::Corrupt("webp: entropy image too small"))?;
                let index = ((entry >> 8) & 0xffff) as usize;
                groups
                    .get(index)
                    .ok_or(Error::Corrupt("webp: huffman group out of range"))?
            }
            None => groups
                .first()
                .ok_or(Error::Corrupt("webp: missing huffman group"))?,
        };

        let code = group.green.read_symbol(br)?;
        if code < 256 {
            let red = group.red.read_symbol(br)?;
            let blue = group.blue.read_symbol(br)?;
            let alpha = group.alpha.read_symbol(br)?;
            let pixel = (u32::from(alpha) << 24)
                | (u32::from(red) << 16)
                | (u32::from(code) << 8)
                | u32::from(blue);
            if let Some(cache) = cache {
                cache.insert(pixel);
            }
            pixels[i] = pixel;
            i += 1;
        } else if code < 280 {
            let length = read_prefix_value(br, u32::from(code) - 256)? as usize;
            let distance_symbol = group.distance.read_symbol(br)?;
            let distance_code = read_prefix_value(br, u32::from(distance_symbol))?;
            let distance = distance_to_pixels(width, distance_code)?;
            if distance > i {
                return Err(Error::Corrupt("webp: copy distance before image start"));
            }
            if length > total - i {
                return Err(Error::Corrupt("webp: copy overruns image"));
            }
            for k in 0..length {
                let pixel = pixels[i + k - distance];
                pixels[i + k] = pixel;
                if let Some(cache) = cache {
                    cache.insert(pixel);
                }
            }
            i += length;
        } else {
            let index = (u32::from(code) - 280) as usize;
            let cache = cache
                .as_ref()
                .ok_or(Error::Corrupt("webp: color cache code without cache"))?;
            pixels[i] = cache.lookup(index);
            i += 1;
        }
    }

    Ok(pixels)
}

pub(crate) const DISTANCE_MAP: [(i8, i8); 120] = [
    (0, 1),
    (1, 0),
    (1, 1),
    (-1, 1),
    (0, 2),
    (2, 0),
    (1, 2),
    (-1, 2),
    (2, 1),
    (-2, 1),
    (2, 2),
    (-2, 2),
    (0, 3),
    (3, 0),
    (1, 3),
    (-1, 3),
    (3, 1),
    (-3, 1),
    (2, 3),
    (-2, 3),
    (3, 2),
    (-3, 2),
    (0, 4),
    (4, 0),
    (1, 4),
    (-1, 4),
    (4, 1),
    (-4, 1),
    (3, 3),
    (-3, 3),
    (2, 4),
    (-2, 4),
    (4, 2),
    (-4, 2),
    (0, 5),
    (3, 4),
    (-3, 4),
    (4, 3),
    (-4, 3),
    (5, 0),
    (1, 5),
    (-1, 5),
    (5, 1),
    (-5, 1),
    (2, 5),
    (-2, 5),
    (5, 2),
    (-5, 2),
    (4, 4),
    (-4, 4),
    (3, 5),
    (-3, 5),
    (5, 3),
    (-5, 3),
    (0, 6),
    (6, 0),
    (1, 6),
    (-1, 6),
    (6, 1),
    (-6, 1),
    (2, 6),
    (-2, 6),
    (6, 2),
    (-6, 2),
    (4, 5),
    (-4, 5),
    (5, 4),
    (-5, 4),
    (3, 6),
    (-3, 6),
    (6, 3),
    (-6, 3),
    (0, 7),
    (7, 0),
    (1, 7),
    (-1, 7),
    (5, 5),
    (-5, 5),
    (7, 1),
    (-7, 1),
    (4, 6),
    (-4, 6),
    (6, 4),
    (-6, 4),
    (2, 7),
    (-2, 7),
    (7, 2),
    (-7, 2),
    (3, 7),
    (-3, 7),
    (7, 3),
    (-7, 3),
    (5, 6),
    (-5, 6),
    (6, 5),
    (-6, 5),
    (8, 0),
    (4, 7),
    (-4, 7),
    (7, 4),
    (-7, 4),
    (8, 1),
    (8, 2),
    (6, 6),
    (-6, 6),
    (8, 3),
    (5, 7),
    (-5, 7),
    (7, 5),
    (-7, 5),
    (8, 4),
    (6, 7),
    (-6, 7),
    (7, 6),
    (-7, 6),
    (8, 5),
    (7, 7),
    (-7, 7),
    (8, 6),
    (8, 7),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_value_codes_0_to_3_are_literal() {
        let mut br = BitReader::new(&[]);
        for code in 0..=3 {
            assert_eq!(read_prefix_value(&mut br, code).unwrap(), code + 1);
        }
        assert_eq!(br.bit_position(), 0);
    }

    #[test]
    fn prefix_value_uses_extra_bits() {
        let mut br = BitReader::new(&[0x01]);
        assert_eq!(read_prefix_value(&mut br, 4).unwrap(), 6);
        let mut br = BitReader::new(&[0x01]);
        assert_eq!(read_prefix_value(&mut br, 5).unwrap(), 8);
    }

    #[test]
    fn prefix_value_max_length_is_4096() {
        let mut br = BitReader::new(&[0xFF, 0x03]);
        assert_eq!(read_prefix_value(&mut br, 23).unwrap(), 4096);
    }

    fn read_prefix_bits(code: u32, extra_bits: u32, extra: u32) -> u32 {
        let mut bytes = [0u8; 3];
        for bit in 0..extra_bits {
            if (extra >> bit) & 1 == 1 {
                bytes[(bit / 8) as usize] |= 1 << (bit % 8);
            }
        }
        let len = extra_bits.div_ceil(8) as usize;
        let mut reader = BitReader::new(&bytes[..len]);
        let value = read_prefix_value(&mut reader, code).unwrap();
        assert_eq!(reader.bit_position(), extra_bits as usize);
        value
    }

    #[test]
    fn prefix_code_inverts_read_prefix_value_exhaustively() {
        for value in 1u32..=1_048_576 {
            let (code, extra_bits, extra) = prefix_code_for(value);
            assert!(code < 40, "value {value} has out-of-range code {code}");
            assert!(
                extra < 1u32 << extra_bits,
                "value {value} extra {extra} does not fit {extra_bits} bits"
            );
            assert_eq!(
                read_prefix_bits(code, extra_bits, extra),
                value,
                "round-trip for value {value}"
            );
        }
    }

    #[test]
    fn prefix_code_for_4096_is_the_last_length_code() {
        assert_eq!(prefix_code_for(4096), (23, 10, 1023));
    }

    #[test]
    fn distance_code_below_120_maps_by_table() {
        assert_eq!(distance_to_pixels(10, 1).unwrap(), 10);
        assert_eq!(distance_to_pixels(10, 2).unwrap(), 1);
        assert_eq!(distance_to_pixels(10, 3).unwrap(), 11);
        assert_eq!(distance_to_pixels(10, 4).unwrap(), 9);
        assert_eq!(distance_to_pixels(10, 5).unwrap(), 20);
        assert_eq!(distance_to_pixels(10, 120).unwrap(), 78);
    }

    #[test]
    fn distance_code_above_120_is_offset() {
        assert_eq!(distance_to_pixels(10, 121).unwrap(), 1);
        assert_eq!(distance_to_pixels(10, 200).unwrap(), 80);
        let err = distance_to_pixels(10, 0).unwrap_err();
        assert!(matches!(err, Error::Corrupt("webp: zero distance code")));
    }

    #[test]
    fn distance_code_for_round_trips_exhaustively() {
        for width in [1u32, 10, 16_384] {
            let codes = DistanceCodes::new(width);
            for distance in 1usize..=1_048_456 {
                let code = distance_code_for(width, distance).expect("reachable distance");
                assert_eq!(
                    codes.code_for(distance),
                    Some(code),
                    "width {width}, distance {distance}"
                );
                assert_eq!(
                    distance_to_pixels(width, code).unwrap(),
                    distance,
                    "width {width}, distance {distance}"
                );
            }
            assert_eq!(distance_code_for(width, 0), None);
            assert_eq!(codes.code_for(0), None);
            assert_eq!(distance_code_for(width, 1_048_457), None);
            assert_eq!(codes.code_for(1_048_457), None);
        }
    }

    #[test]
    fn distance_code_for_prefers_the_first_table_code() {
        assert_eq!(distance_code_for(10, 10), Some(1));
        assert_eq!(distance_code_for(10, 1), Some(2));
    }

    #[test]
    fn distance_is_clamped_to_one() {
        assert_eq!(distance_to_pixels(1, 4).unwrap(), 1);
    }

    #[test]
    fn color_cache_hashes_with_multiplier() {
        let mut cache = ColorCache::new(4);
        let pixel = 0x1234_5678u32;
        cache.insert(pixel);
        let index = (0x1e35_a7bd_u32.wrapping_mul(pixel) >> 28) as usize;
        assert_eq!(cache.entries[index], pixel);
        assert_eq!(cache.lookup(index), pixel);
        assert_eq!(cache.len(), 16);
        let unwritten = (index + 1) % 16;
        assert_eq!(cache.lookup(unwritten), 0);
        assert_eq!(cache.lookup(15), 0);
    }

    #[test]
    fn read_header_parses_dimensions() {
        let mut br = BitReader::new(&[0x2f, 0x0F, 0x80, 0x03, 0x00]);
        let header = read_header(&mut br).unwrap();
        assert_eq!(header.width, 16);
        assert_eq!(header.height, 15);

        let mut br = BitReader::new(&[0x2f, 0x00, 0x00, 0x00, 0x20]);
        let err = read_header(&mut br).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("webp: unsupported vp8l version")
        ));
    }

    #[test]
    fn div_round_up_rounds_up() {
        assert_eq!(div_round_up(5, 4), 2);
        assert_eq!(div_round_up(4, 4), 1);
        assert_eq!(div_round_up(1, 1), 1);
    }
}
