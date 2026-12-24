//! The encoder's entry point and container, and the VP8L (lossless) encoder:
//! subtract-green and predictor transforms, then literals + LZ77 + colour cache.

use primateria_core::{
    EncodeOptions, Encoder, Error, ImageBuffer, Object, PixelFormat, Result, Sequence,
};

use crate::bitwriter::BitWriter;
use crate::decoder::{prefix_code_for, ColorCache, DistanceCodes, StreamLevel};
use crate::huffman_writer::{canonical_codes, huffman_lengths, write_huffman_code};
use crate::matcher::Matcher;
use crate::transforms::{choose_predictors, predictor_forward, subtract_green_forward};
use crate::vp8;

/// Colour-cache size written in the 4-bit field (the decoder accepts 1..=11).
const CACHE_BITS: u8 = 8;
const CACHE_SIZE: usize = 1 << CACHE_BITS;
/// 256 literals + 24 length codes + `CACHE_SIZE` cache codes.
const GREEN_ALPHABET: usize = 256 + 24 + CACHE_SIZE;
const DISTANCE_ALPHABET: usize = 40;
/// Shortest copy that starts at a pixel the colour cache holds. A cache hit costs at least
/// a bit per pixel, too much for a flat area or gradient, but less than a short copy.
const MIN_CACHED_COPY: usize = 8;
const MAX_DIMENSION: u32 = 16_384;
const MAX_LOSSY_DIMENSION: u32 = 16_383;
/// Each block of `1 << PREDICTOR_BITS` pixels squared has its own predictor.
const PREDICTOR_BITS: u32 = 4;

/// Writes `Object::Image` as a WebP: lossless (`VP8L`), or lossy (`VP8`) when
/// `EncodeOptions::quality` is set. Lossy files keep alpha exactly, in an `ALPH`
/// chunk. With `meta.exif` or an RGB `meta.icc` the file is extended (`VP8X`) and
/// carries them as `EXIF` and `ICCP` chunks. An animation is a file of such pictures.
#[derive(Debug, Default, Clone, Copy)]
pub struct WebpEncoder;

impl Encoder for WebpEncoder {
    fn encode(&self, obj: &Object, opts: &EncodeOptions) -> Result<Vec<u8>> {
        let image = obj.image()?;
        let buffer = &image.buffer;
        if buffer.width == 0 || buffer.height == 0 {
            return Err(Error::Corrupt("webp: zero dimension"));
        }
        let max = match opts.quality() {
            Some(_) => MAX_LOSSY_DIMENSION,
            None => MAX_DIMENSION,
        };
        if buffer.width > max || buffer.height > max {
            return Err(Error::LimitExceeded("webp: dimension"));
        }
        let expected = ImageBuffer::expected_len(buffer.width, buffer.height, buffer.format)
            .ok_or(Error::Corrupt("webp: pixel data size mismatch"))?;
        if buffer.data.len() != expected {
            return Err(Error::Corrupt("webp: pixel data size mismatch"));
        }

        let mut pictures = Vec::new();
        let mut animation = None;
        if let Some(Sequence::Animation(sequence)) = &image.sequence {
            sequence.check(buffer.width, buffer.height)?;
            let plays = sequence.plays.min(u32::from(u16::MAX)) as u16;
            // After a background colour that viewers do not show.
            animation = Some([[0; 4].as_slice(), &plays.to_le_bytes()].concat());
            pictures.push((picture(buffer, opts.quality())?, [0, 0], sequence.delay));
            for frame in &sequence.frames {
                let picture = picture(&frame.buffer, opts.quality())?;
                pictures.push((picture, [frame.x, frame.y], frame.delay));
            }
        } else {
            pictures.push((picture(buffer, opts.quality())?, [0, 0], 0));
        }
        let alpha_is_used = pictures.iter().any(|(p, ..)| p.alpha_is_used);
        // WebP is RGB(A), so only an RGB profile describes it.
        let icc = image
            .meta
            .icc
            .as_deref()
            .filter(|_| image.meta.icc_colour_space() == Some(*b"RGB "));
        let exif = image.meta.exif.as_deref();
        if let [(only, ..)] = &pictures[..] {
            if icc.is_none() && exif.is_none() && only.alpha.is_none() && animation.is_none() {
                return container(&only.chunks());
            }
        }
        // VP8X: flags (ICC 0x20, alpha 0x10, EXIF 0x08, animation 0x02), 3 reserved bytes,
        // then the canvas width and height less one, 24-bit little-endian.
        let flags = (0x20 * u8::from(icc.is_some()))
            | (0x10 * u8::from(alpha_is_used))
            | (0x08 * u8::from(exif.is_some()))
            | (0x02 * u8::from(animation.is_some()));
        let mut vp8x = vec![flags, 0, 0, 0];
        vp8x.extend_from_slice(&(buffer.width - 1).to_le_bytes()[..3]);
        vp8x.extend_from_slice(&(buffer.height - 1).to_le_bytes()[..3]);
        let mut chunks: Vec<([u8; 4], &[u8])> = vec![(*b"VP8X", &vp8x)];
        chunks.extend(icc.map(|icc| (*b"ICCP", icc)));
        let mut frames = Vec::new();
        if let Some(animation) = &animation {
            chunks.push((*b"ANIM", animation));
            for (picture, place, delay) in &pictures {
                frames.push(picture.frame(*place, *delay)?);
            }
            chunks.extend(frames.iter().map(|frame| (*b"ANMF", frame.as_slice())));
        } else {
            chunks.extend(pictures.iter().flat_map(|(picture, ..)| picture.chunks()));
        }
        chunks.extend(exif.map(|exif| (*b"EXIF", exif)));
        container(&chunks)
    }
}

/// The coded pixels of a still image or of a frame.
struct Picture {
    width: u32,
    height: u32,
    fourcc: [u8; 4],
    payload: Vec<u8>,
    /// The `ALPH` chunk of a lossy one with transparency.
    alpha: Option<Vec<u8>>,
    alpha_is_used: bool,
}

impl Picture {
    fn chunks(&self) -> Vec<([u8; 4], &[u8])> {
        let alpha = self.alpha.as_deref().map(|alpha| (*b"ALPH", alpha));
        let mut chunks: Vec<_> = alpha.into_iter().collect();
        chunks.push((self.fourcc, &self.payload));
        chunks
    }

    /// An `ANMF` chunk: the place halved, the size less one and the time, all in 24 bits,
    /// then a flag that the frame replaces what is there, alpha included.
    fn frame(&self, [x, y]: [u32; 2], delay: u32) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let delay = delay.min(0xFF_FFFF);
        for value in [x / 2, y / 2, self.width - 1, self.height - 1, delay] {
            out.extend_from_slice(&value.to_le_bytes()[..3]);
        }
        out.push(0x02);
        push_chunks(&mut out, &self.chunks())?;
        Ok(out)
    }
}

/// Lossy when there is a quality.
fn picture(buffer: &ImageBuffer, quality: Option<u8>) -> Result<Picture> {
    let (width, height) = (buffer.width, buffer.height);
    let rgba = buffer.to_format(PixelFormat::Rgba8)?;
    let pixels = pack_argb(&rgba.data);
    let alpha_is_used = pixels.iter().any(|pixel| pixel >> 24 != 255);
    let (fourcc, payload, alpha) = match quality {
        None => {
            let payload = encode_vp8l(width, height, alpha_is_used, pixels)?;
            (*b"VP8L", payload, None)
        }
        Some(quality) => {
            let payload = vp8::encode(&rgba.data, width, height, quality)?;
            let alpha = alpha_is_used
                .then(|| encode_alpha(width, height, &pixels))
                .transpose()?;
            (*b"VP8 ", payload, alpha)
        }
    };
    Ok(Picture {
        width,
        height,
        fourcc,
        payload,
        alpha,
        alpha_is_used,
    })
}

/// The `ALPH` chunk of a lossy image: one byte that says "compressed, not filtered",
/// then alpha as the green of a lossless image, without the 5 bytes of its header.
fn encode_alpha(width: u32, height: u32, pixels: &[u32]) -> Result<Vec<u8>> {
    let grey = pixels
        .iter()
        .map(|pixel| 0xff00_0000 | ((pixel >> 24) * 0x01_0101))
        .collect();
    let mut chunk = encode_vp8l(width, height, false, grey)?;
    chunk.drain(1..5);
    chunk[0] = 1;
    Ok(chunk)
}

/// Packs `Rgba8` bytes into the ARGB pixels the VP8L stream codes.
fn pack_argb(rgba: &[u8]) -> Vec<u32> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .map(|&[r, g, b, a]| u32::from_be_bytes([a, r, g, b]))
        .collect()
}

/// One encoding decision: a literal, an LZ77 copy, or a colour-cache hit.
enum Token {
    Literal(u32),
    Copy { len: u16, distance_code: u32 },
    Cache(u16),
}

/// The deterministic greedy tokenizer, with its match finder and colour cache.
struct Tokenizer<'a> {
    pixels: &'a [u32],
    pos: usize,
    matcher: Matcher,
    cache: ColorCache,
    distance_codes: DistanceCodes,
}

impl<'a> Tokenizer<'a> {
    fn new(pixels: &'a [u32], width: u32) -> Self {
        Tokenizer {
            pixels,
            pos: 0,
            matcher: Matcher::new(pixels.len()),
            cache: ColorCache::new(CACHE_BITS),
            distance_codes: DistanceCodes::new(width),
        }
    }

    fn next_token(&mut self) -> Option<Token> {
        if self.pos >= self.pixels.len() {
            return None;
        }
        let pixel = self.pixels[self.pos];

        let index = self.cache.index(pixel);
        let cached = self.cache.lookup(index) == pixel;

        // Few candidates for a cached pixel: more make smooth photos slower, not smaller.
        let (min_copy, max_depth) = if cached { (MIN_CACHED_COPY, 2) } else { (0, 8) };
        let copy = self.matcher.find(self.pixels, self.pos, max_depth);
        if let Some((len, distance)) = copy.filter(|&(len, _)| len >= min_copy) {
            if let Some(distance_code) = self.distance_codes.code_for(distance) {
                for offset in 0..len {
                    let copy_pos = self.pos + offset;
                    let copy_pixel = self.pixels[copy_pos];
                    self.cache.insert(copy_pixel);
                    self.matcher.insert(copy_pos, copy_pixel);
                }
                self.pos += len;
                return Some(Token::Copy {
                    len: len as u16,
                    distance_code,
                });
            }
        }

        self.matcher.insert(self.pos, pixel);
        self.pos += 1;
        // The decoder does not re-insert on a cache hit, so neither do we.
        if cached {
            return Some(Token::Cache(index as u16));
        }
        self.cache.insert(pixel);
        Some(Token::Literal(pixel))
    }
}

struct Histograms {
    green: Vec<u32>,
    red: Vec<u32>,
    blue: Vec<u32>,
    alpha: Vec<u32>,
    distance: Vec<u32>,
}

fn build_histograms(tokens: &[Token]) -> Histograms {
    let mut histograms = Histograms {
        green: vec![0; GREEN_ALPHABET],
        red: vec![0; 256],
        blue: vec![0; 256],
        alpha: vec![0; 256],
        distance: vec![0; DISTANCE_ALPHABET],
    };

    for token in tokens {
        match *token {
            Token::Literal(pixel) => {
                histograms.green[((pixel >> 8) & 0xff) as usize] += 1;
                histograms.red[((pixel >> 16) & 0xff) as usize] += 1;
                histograms.blue[(pixel & 0xff) as usize] += 1;
                histograms.alpha[((pixel >> 24) & 0xff) as usize] += 1;
            }
            Token::Copy { len, distance_code } => {
                let (length_code, _, _) = prefix_code_for(u32::from(len));
                histograms.green[256 + length_code as usize] += 1;
                let (code, _, _) = prefix_code_for(distance_code);
                histograms.distance[code as usize] += 1;
            }
            Token::Cache(index) => histograms.green[280 + usize::from(index)] += 1,
        }
    }
    histograms
}

/// A built Huffman alphabet. `single` means the decoder consumes no bits for it.
struct Alphabet {
    codes: Vec<u32>,
    lengths: Vec<u8>,
    single: bool,
}

impl Alphabet {
    fn build(freqs: &[u32]) -> Self {
        let lengths = huffman_lengths(freqs, 15);
        let codes = canonical_codes(&lengths);
        let single = lengths.iter().filter(|&&length| length != 0).count() == 1;
        Alphabet {
            codes,
            lengths,
            single,
        }
    }

    fn write_symbol(&self, writer: &mut BitWriter, symbol: usize) {
        if self.single {
            return;
        }
        if let (Some(&code), Some(&length)) = (self.codes.get(symbol), self.lengths.get(symbol)) {
            writer.write_code(code, length);
        }
    }

    fn write_definition(&self, writer: &mut BitWriter) {
        write_huffman_code(writer, &self.lengths);
    }
}

fn encode_vp8l(
    width: u32,
    height: u32,
    alpha_is_used: bool,
    mut pixels: Vec<u32>,
) -> Result<Vec<u8>> {
    let mut writer = BitWriter::new();
    writer.push_bits(0x2f, 8);
    writer.push_bits(width - 1, 14);
    writer.push_bits(height - 1, 14);
    writer.push_bits(u32::from(alpha_is_used), 1);
    writer.push_bits(0, 3); // version

    // The transforms can hide the repeats of a flat or few-colour image from the colour
    // cache and the match finder, so such an image is also coded without them.
    let untransformed = (!is_photo(&pixels)).then(|| {
        let mut writer = writer.clone();
        writer.push_bits(0, 1); // no transform
        write_image(&mut writer, width, &pixels, StreamLevel::Main);
        writer.finish()
    });

    writer.push_bits(1, 1);
    writer.push_bits(2, 2); // subtract green
    subtract_green_forward(&mut pixels);
    writer.push_bits(1, 1);
    writer.push_bits(0, 2); // predictor
    writer.push_bits(PREDICTOR_BITS - 2, 3);
    let modes = choose_predictors(&pixels, width, height, PREDICTOR_BITS)?;
    write_image(&mut writer, modes.width, &modes.pixels, StreamLevel::Sub);
    predictor_forward(&mut pixels, width, height, PREDICTOR_BITS, &modes)?;
    writer.push_bits(0, 1); // no more transforms
    write_image(&mut writer, width, &pixels, StreamLevel::Main);
    let transformed = writer.finish();

    Ok(match untransformed {
        Some(bytes) if bytes.len() <= transformed.len() => bytes,
        _ => transformed,
    })
}

/// Whether more than a quarter of the pixels bring both a colour and a pair of
/// neighbours not seen lately, as in a photo, which the transforms make smaller.
/// Small images are `false`: coding them twice is cheap.
// shortcut: a photo tiled further apart than `pairs` remembers passes too, and can come
// out larger than untransformed; give `pairs` more bits if such images matter.
fn is_photo(pixels: &[u32]) -> bool {
    let mut colours = ColorCache::new(11);
    let mut pairs = ColorCache::new(16);
    let is_new = |cache: &mut ColorCache, key: u32| {
        let new = cache.lookup(cache.index(key)) != key;
        cache.insert(key);
        new
    };
    let new = pixels
        .windows(2)
        .filter(|pair| {
            is_new(&mut colours, pair[1])
                & is_new(&mut pairs, pair[0].rotate_left(5).wrapping_add(pair[1]))
        })
        .count();
    pixels.len() > 1 << 14 && new > pixels.len() / 4
}

/// Writes one image: colour-cache size, prefix codes, then the coded pixels.
fn write_image(writer: &mut BitWriter, width: u32, pixels: &[u32], level: StreamLevel) {
    let mut tokenizer = Tokenizer::new(pixels, width);
    let mut tokens = Vec::with_capacity(pixels.len());
    tokens.extend(std::iter::from_fn(|| tokenizer.next_token()));
    let histograms = build_histograms(&tokens);
    let alphabets = Alphabets {
        green: Alphabet::build(&histograms.green),
        red: Alphabet::build(&histograms.red),
        blue: Alphabet::build(&histograms.blue),
        alpha: Alphabet::build(&histograms.alpha),
        distance: Alphabet::build(&histograms.distance),
    };

    writer.push_bits(1, 1); // colour cache present
    writer.push_bits(u32::from(CACHE_BITS), 4);
    if level == StreamLevel::Main {
        writer.push_bits(0, 1); // one meta-group
    }

    alphabets.green.write_definition(writer);
    alphabets.red.write_definition(writer);
    alphabets.blue.write_definition(writer);
    alphabets.alpha.write_definition(writer);
    alphabets.distance.write_definition(writer);

    emit_tokens(writer, &tokens, &alphabets);
}

struct Alphabets {
    green: Alphabet,
    red: Alphabet,
    blue: Alphabet,
    alpha: Alphabet,
    distance: Alphabet,
}

fn emit_tokens(writer: &mut BitWriter, tokens: &[Token], alphabets: &Alphabets) {
    for token in tokens {
        match *token {
            Token::Literal(pixel) => {
                alphabets
                    .green
                    .write_symbol(writer, ((pixel >> 8) & 0xff) as usize);
                alphabets
                    .red
                    .write_symbol(writer, ((pixel >> 16) & 0xff) as usize);
                alphabets.blue.write_symbol(writer, (pixel & 0xff) as usize);
                alphabets
                    .alpha
                    .write_symbol(writer, ((pixel >> 24) & 0xff) as usize);
            }
            Token::Copy { len, distance_code } => {
                let (length_code, extra_bits, extra) = prefix_code_for(u32::from(len));
                alphabets
                    .green
                    .write_symbol(writer, 256 + length_code as usize);
                writer.push_bits(extra, extra_bits);
                let (code, extra_bits, extra) = prefix_code_for(distance_code);
                alphabets.distance.write_symbol(writer, code as usize);
                writer.push_bits(extra, extra_bits);
            }
            Token::Cache(index) => alphabets
                .green
                .write_symbol(writer, 280 + usize::from(index)),
        }
    }
}

/// `RIFF | size | WEBP`, then each chunk as `fourcc | length | data | pad`.
fn container(chunks: &[([u8; 4], &[u8])]) -> Result<Vec<u8>> {
    let too_large = || Error::LimitExceeded("webp: payload too large");
    let body: usize = chunks
        .iter()
        .map(|(_, data)| 8 + data.len().next_multiple_of(2))
        .sum();
    let riff_size = u32::try_from(body + 4).map_err(|_| too_large())?;

    let mut out = Vec::with_capacity(8 + riff_size as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WEBP");
    push_chunks(&mut out, chunks)?;
    Ok(out)
}

fn push_chunks(out: &mut Vec<u8>, chunks: &[([u8; 4], &[u8])]) -> Result<()> {
    for (fourcc, data) in chunks {
        let length = u32::try_from(data.len())
            .map_err(|_| Error::LimitExceeded("webp: payload too large"))?;
        out.extend_from_slice(fourcc);
        out.extend_from_slice(&length.to_le_bytes());
        out.extend_from_slice(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::WebpDecoder;
    use primateria_core::{
        DecodeContext, Decoder, EncodeOptions, Encoder, Image, ImageBuffer, Limits, Object,
        PixelFormat,
    };

    fn object(width: u32, height: u32, format: PixelFormat, data: Vec<u8>) -> Object<'static> {
        let buffer = ImageBuffer::new(width, height, format, data).expect("buffer");
        Object::Image(Image::new(buffer))
    }

    fn encode(obj: &Object) -> Vec<u8> {
        WebpEncoder
            .encode(obj, &EncodeOptions::default())
            .expect("encode")
    }

    fn decode_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let object = WebpDecoder
            .decode(bytes, &DecodeContext::new(&Limits::default()))
            .expect("decode");
        let image = object.as_image().expect("image object");
        (
            image.buffer.width,
            image.buffer.height,
            image.buffer.data.clone(),
        )
    }

    fn assert_roundtrip(obj: &Object, width: u32, height: u32, expected: &[u8]) {
        let bytes = encode(obj);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WEBP");
        assert_eq!(&bytes[12..16], b"VP8L");
        assert_eq!(
            decode_rgba(&bytes),
            (width, height, expected.to_vec()),
            "decoder round-trip"
        );
        assert_eq!(encode(obj), bytes, "encoding is deterministic");
    }

    #[test]
    fn encodes_one_by_one() {
        let obj = object(1, 1, PixelFormat::Rgba8, vec![10, 20, 30, 40]);
        assert_roundtrip(&obj, 1, 1, &[10, 20, 30, 40]);
    }

    #[test]
    fn encodes_two_by_two() {
        let data = vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        let obj = object(2, 2, PixelFormat::Rgba8, data.clone());
        assert_roundtrip(&obj, 2, 2, &data);
    }

    #[test]
    fn encodes_a_gradient() {
        let (width, height) = (17u32, 13u32);
        let mut data = Vec::new();
        for y in 0..height {
            for x in 0..width {
                data.extend_from_slice(&[
                    (x * 7) as u8,
                    (y * 11) as u8,
                    ((x + y) * 3) as u8,
                    (255 - (x * y)) as u8,
                ]);
            }
        }
        let obj = object(width, height, PixelFormat::Rgba8, data.clone());
        assert_roundtrip(&obj, width, height, &data);
    }

    #[test]
    fn encodes_one_flat_colour() {
        let (width, height) = (8u32, 8u32);
        let mut data = Vec::new();
        for _ in 0..width * height {
            data.extend_from_slice(&[200, 30, 40, 255]);
        }
        let obj = object(width, height, PixelFormat::Rgba8, data.clone());
        assert_roundtrip(&obj, width, height, &data);
    }

    /// Whether the VP8L stream starts with a transform: the bit after its 40-bit header.
    fn is_transformed(webp: &[u8]) -> bool {
        webp[20 + 5] & 1 == 1
    }

    #[test]
    fn transforms_are_left_out_where_they_cost_bytes() {
        let (width, height) = (200u32, 100u32);
        let mut state = 1u32;
        let mut noise = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state >> 24
        };
        let four_colours: Vec<u8> = (0..width * height)
            .flat_map(|_| {
                [[9, 80, 200, 255], [250, 3, 77, 255], [0; 4], [31; 4]][noise() as usize % 4]
            })
            .collect();
        let photo_like: Vec<u8> = (0..width * height)
            .flat_map(|i| {
                let (x, y) = (i % width, i / width);
                [
                    x + noise() % 8,
                    x / 2 + y + noise() % 8,
                    y + noise() % 8,
                    255,
                ]
                .map(|v| v as u8)
            })
            .collect();
        for (data, transformed) in [(four_colours, false), (photo_like, true)] {
            let obj = object(width, height, PixelFormat::Rgba8, data.clone());
            assert_roundtrip(&obj, width, height, &data);
            assert_eq!(is_transformed(&encode(&obj)), transformed);
        }
    }

    #[test]
    fn a_smooth_gradient_takes_less_than_a_bit_per_pixel() {
        // A sky of equal rows and a flat disc: cache hits alone cost a bit per pixel.
        let (width, height) = (300u32, 200u32);
        let data: Vec<u8> = (0..width * height)
            .flat_map(|i| {
                let (x, y) = (i % width, i / width);
                if x.abs_diff(200).pow(2) + y.abs_diff(90).pow(2) < 900 {
                    [255, 243, 201, 255]
                } else {
                    [28 + y * 4 / 5, 47 + y / 3, 107 - y / 9, 255].map(|v| v as u8)
                }
            })
            .collect();
        let obj = object(width, height, PixelFormat::Rgba8, data.clone());
        assert_roundtrip(&obj, width, height, &data);
        let size = encode(&obj).len();
        assert!(size < (width * height / 8) as usize, "{size} bytes");
    }

    #[test]
    fn encodes_transparent_black() {
        // The cache starts zeroed, so the very first pixel is a cache hit.
        let (width, height) = (4u32, 4u32);
        let data = vec![0u8; (width * height * 4) as usize];
        let obj = object(width, height, PixelFormat::Rgba8, data.clone());
        assert_roundtrip(&obj, width, height, &data);
    }

    #[test]
    fn encodes_an_alpha_ramp() {
        let (width, height) = (16u32, 1u32);
        let mut data = Vec::new();
        for x in 0..width {
            data.extend_from_slice(&[x as u8, (255 - x) as u8, 128, (x * 16) as u8]);
        }
        let obj = object(width, height, PixelFormat::Rgba8, data.clone());
        assert_roundtrip(&obj, width, height, &data);
    }

    #[test]
    fn all_pixel_formats_round_trip_to_expected_rgba() {
        let cases = [
            (
                PixelFormat::Rgba8,
                vec![1, 2, 3, 4, 5, 6, 7, 8],
                vec![1, 2, 3, 4, 5, 6, 7, 8],
            ),
            (
                PixelFormat::Rgb8,
                vec![1, 2, 3, 4, 5, 6],
                vec![1, 2, 3, 255, 4, 5, 6, 255],
            ),
            (
                PixelFormat::Gray8,
                vec![7, 9],
                vec![7, 7, 7, 255, 9, 9, 9, 255],
            ),
            (
                PixelFormat::GrayAlpha8,
                vec![7, 4, 9, 8],
                vec![7, 7, 7, 4, 9, 9, 9, 8],
            ),
        ];
        for (format, data, expected) in cases {
            let obj = object(2, 1, format, data);
            assert_roundtrip(&obj, 2, 1, &expected);
        }
    }

    #[test]
    fn too_wide_is_limit_exceeded() {
        let obj = object(16_385, 1, PixelFormat::Gray8, vec![0; 16_385]);
        let err = WebpEncoder
            .encode(&obj, &EncodeOptions::default())
            .unwrap_err();
        assert!(matches!(err, Error::LimitExceeded("webp: dimension")));
    }

    #[test]
    fn pixel_data_size_mismatch_is_corrupt() {
        let obj = Object::Image(Image::new(ImageBuffer {
            width: 2,
            height: 2,
            format: PixelFormat::Rgba8,
            data: vec![0; 15],
        }));
        let err = WebpEncoder
            .encode(&obj, &EncodeOptions::default())
            .unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("webp: pixel data size mismatch")
        ));
    }

    #[test]
    fn zero_dimension_is_corrupt() {
        let obj = Object::Image(Image::new(ImageBuffer {
            width: 0,
            height: 1,
            format: PixelFormat::Rgba8,
            data: Vec::new(),
        }));
        let err = WebpEncoder
            .encode(&obj, &EncodeOptions::default())
            .unwrap_err();
        assert!(matches!(err, Error::Corrupt("webp: zero dimension")));
    }
}
