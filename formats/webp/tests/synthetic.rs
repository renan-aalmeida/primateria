//! Hand-built VP8L streams for entropy paths the committed fixtures may not reach:
//! LZ77 backward references, the colour cache, and multi-group meta-prefix codes.
//!
//! Each stream is cross-checked against the `image` oracle, so our decoder and
//! libwebp must agree on bytes built from the specification rather than from our
//! own encoder.

use primateria_core::{DecodeContext, Decoder, Limits};
use primateria_format_webp::WebpDecoder;

/// Order in which the 19 code-length-code lengths appear (spec §4.3.1).
const CODE_LENGTH_ORDER: [usize; 19] = [
    17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

struct BitWriter {
    bytes: Vec<u8>,
    bit_count: usize,
}

impl BitWriter {
    fn new() -> Self {
        BitWriter {
            bytes: Vec::new(),
            bit_count: 0,
        }
    }

    /// Writes `count` bits LSB-first, the order the decoder reads them.
    fn push(&mut self, value: u32, count: u32) {
        for i in 0..count {
            if self.bit_count.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let bit = ((value >> i) & 1) as u8;
            if let Some(byte) = self.bytes.last_mut() {
                *byte |= bit << (self.bit_count % 8);
            }
            self.bit_count += 1;
        }
    }

    /// Writes a Huffman code value most-significant bit first.
    fn push_code(&mut self, code: u32, length: u32) {
        for i in (0..length).rev() {
            self.push((code >> i) & 1, 1);
        }
    }

    fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

/// `0x2f`, 14-bit width-1, 14-bit height-1, alpha flag, version 0.
fn write_header(w: &mut BitWriter, width: u32, height: u32) {
    w.push(0x2f, 8);
    w.push(width - 1, 14);
    w.push(height - 1, 14);
    w.push(0, 1);
    w.push(0, 3);
}

/// Simple code with exactly one symbol: zero bits per decoded symbol.
fn write_simple(w: &mut BitWriter, symbol: u32) {
    w.push(1, 1); // simple code
    w.push(0, 1); // one symbol
    if symbol <= 1 {
        w.push(0, 1); // first symbol coded in 1 bit
        w.push(symbol, 1);
    } else {
        w.push(1, 1); // first symbol coded in 8 bits
        w.push(symbol, 8);
    }
}

/// Simple code with two symbols, each coded in one bit, in ascending symbol order.
fn write_simple_pair(w: &mut BitWriter, low: u32, high: u32) {
    assert!(low < high);
    w.push(1, 1); // simple code
    w.push(1, 1); // two symbols
    w.push(0, 1); // first symbol coded in 1 bit
    w.push(low, 1);
    w.push(high, 8);
}

/// Emits a normal-form prefix code for `lengths`, by writing the code lengths with a
/// tiny code-length code. Supports up to four distinct length values.
fn write_normal_code(w: &mut BitWriter, lengths: &[u8]) {
    let mut values: Vec<u8> = lengths.to_vec();
    values.sort_unstable();
    values.dedup();
    assert!(
        (1..=4).contains(&values.len()),
        "helper supports 1..=4 distinct lengths, got {values:?}"
    );

    let code_length_code_lengths: Vec<u8> = match values.len() {
        1 => vec![1],
        2 => vec![1, 1],
        3 => vec![1, 2, 2],
        _ => vec![2, 2, 2, 2],
    };

    // Canonical assignment over the code-length symbols, by (length, symbol).
    let mut order: Vec<(u8, u8)> = values
        .iter()
        .copied()
        .zip(code_length_code_lengths.iter().copied())
        .map(|(value, length)| (length, value))
        .collect();
    order.sort_unstable();
    let mut codes: Vec<(u8, u32, u32)> = Vec::new(); // (value, code, length)
    let mut code = 0u32;
    let mut previous_length = 0u32;
    for (length, value) in order {
        let length = u32::from(length);
        code <<= length - previous_length;
        codes.push((value, code, length));
        code += 1;
        previous_length = length;
    }

    let lookup = |value: u8| -> (u32, u32) {
        let entry = codes.iter().find(|(v, _, _)| *v == value);
        let (_, code, length) = entry.expect("length value has a code");
        (*code, *length)
    };

    w.push(0, 1); // normal code
    w.push(15, 4); // num_code_lengths = 19
    for &symbol in CODE_LENGTH_ORDER.iter() {
        let length = values
            .iter()
            .position(|value| usize::from(*value) == symbol)
            .map(|index| code_length_code_lengths[index])
            .unwrap_or(0);
        w.push(u32::from(length), 3);
    }
    w.push(0, 1); // max_symbol = alphabet_size
    for &length in lengths {
        let (code, code_length) = lookup(length);
        w.push_code(code, code_length);
    }
}

fn vp8l_container(stream: Vec<u8>) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(b"VP8L");
    body.extend_from_slice(&(stream.len() as u32).to_le_bytes());
    body.extend_from_slice(&stream);
    if stream.len() % 2 == 1 {
        body.push(0);
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(&body);
    out
}

/// Decodes with us and with the oracle, asserts they agree, returns our RGBA.
fn assert_oracle(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let object = WebpDecoder
        .decode(bytes, &DecodeContext::new(&Limits::default()))
        .expect("our decoder accepts the synthetic stream");
    let image = object.as_image().expect("image object");
    let width = image.buffer.width;
    let height = image.buffer.height;
    let data = image.buffer.data.clone();

    let oracle = image::load_from_memory(bytes)
        .expect("oracle accepts the synthetic stream")
        .to_rgba8();
    assert_eq!(width, oracle.width());
    assert_eq!(height, oracle.height());
    assert_eq!(data, oracle.as_raw().as_slice());
    (width, height, data)
}

fn cache_index(argb: u32, bits: u32) -> u32 {
    (0x1e35_a7bd_u32.wrapping_mul(argb)) >> (32 - bits)
}

/// 4×2, one Huffman group, colour cache on, then: literal, cache hit, literal,
/// literal, and two LZ77 copies of length 2 at distance 4.
#[test]
fn synthetic_stream_exercises_lz77_and_color_cache() {
    let cache_bits = 4u32;
    let pixel = 0xFF00_2000u32; // a=255, r=0, g=0x20, b=0
    let index = cache_index(pixel, cache_bits);
    let cache_symbol = 280 + index;

    let mut w = BitWriter::new();
    write_header(&mut w, 4, 2);

    w.push(0, 1); // no transforms
    w.push(1, 1); // colour cache present
    w.push(cache_bits, 4);
    w.push(0, 1); // no meta-prefix codes

    // One group, in the order green, red, blue, alpha, distance.
    let mut green_lengths = vec![0u8; 256 + 24 + (1 << cache_bits)];
    green_lengths[0x20] = 1; // literal 0x20
    green_lengths[257] = 2; // length prefix code 1 → copy length 2
    green_lengths[cache_symbol as usize] = 2;
    write_normal_code(&mut w, &green_lengths);
    write_simple(&mut w, 0); // red
    write_simple(&mut w, 0); // blue
    write_simple(&mut w, 255); // alpha
    write_simple(&mut w, 0); // distance prefix code 0 → distance = width

    // Green lengths {0x20: 1, 257: 2, cache_symbol: 2} → canonical codes:
    // 0x20 → 0, 257 → 2, cache_symbol → 3.
    w.push_code(0, 1); // i = 0: literal
    w.push_code(3, 2); // i = 1: colour-cache hit
    w.push_code(0, 1); // i = 2: literal
    w.push_code(0, 1); // i = 3: literal
    w.push_code(2, 2); // i = 4: copy length 2 at distance 4
    w.push_code(2, 2); // i = 6: copy length 2 at distance 4

    let bytes = vp8l_container(w.finish());
    let (width, height, data) = assert_oracle(&bytes);

    assert_eq!((width, height), (4, 2));
    assert_eq!(data.len(), 4 * 2 * 4);
    let expected: Vec<u8> = std::iter::repeat_n([0x00, 0x20, 0x00, 0xFF], 8)
        .flatten()
        .collect();
    assert_eq!(data, expected, "literal, cache hit and LZ77 copies");
}

/// 8×2 with two meta-prefix groups: prefix_bits = 2 gives a 2×1 entropy image, so the
/// left half of the image uses group 0 (green 0x20) and the right half group 1 (0x40).
#[test]
fn synthetic_stream_exercises_meta_prefix_groups() {
    let mut w = BitWriter::new();
    write_header(&mut w, 8, 2);

    w.push(0, 1); // no transforms
    w.push(0, 1); // no colour cache
    w.push(1, 1); // meta-prefix codes present
    w.push(0, 3); // prefix_bits = read_bits(3) + 2 = 2 → entropy image 2×1

    // --- entropy image (Sub stream, 2×1) ---
    w.push(0, 1); // no colour cache in the sub-stream
    write_simple_pair(&mut w, 0, 1); // green: symbols 0 and 1
    write_simple(&mut w, 0); // red
    write_simple(&mut w, 0); // blue
    write_simple(&mut w, 0); // alpha
    write_simple(&mut w, 0); // distance
    w.push(0, 1); // pixel 0 → green 0 → group 0
    w.push(1, 1); // pixel 1 → green 1 → group 1

    // --- two Huffman groups ---
    write_simple(&mut w, 0x20); // group 0 green
    write_simple(&mut w, 0);
    write_simple(&mut w, 0);
    write_simple(&mut w, 255);
    write_simple(&mut w, 0);
    write_simple(&mut w, 0x40); // group 1 green
    write_simple(&mut w, 0);
    write_simple(&mut w, 0);
    write_simple(&mut w, 255);
    write_simple(&mut w, 0);

    // Every group uses single-symbol codes, so the 16 pixels consume no bits.
    let bytes = vp8l_container(w.finish());
    let (width, height, data) = assert_oracle(&bytes);

    assert_eq!((width, height), (8, 2));
    let group0 = [0x00, 0x20, 0x00, 0xFF];
    let group1 = [0x00, 0x40, 0x00, 0xFF];
    let mut expected = Vec::new();
    for _row in 0..2 {
        for _ in 0..4 {
            expected.extend_from_slice(&group0);
        }
        for _ in 0..4 {
            expected.extend_from_slice(&group1);
        }
    }
    assert_eq!(data, expected, "left half group 0, right half group 1");
}

/// 8×2: colour indexing first, then a predictor over the *reduced* 2-pixel-wide
/// image, then residuals for 2×2 reduced pixels. Pins plan Review Focus item 4: the
/// palette's width reduction reaches later transforms and the LZ77 pixel count.
#[test]
fn synthetic_stream_applies_predictor_after_color_indexing() {
    let mut w = BitWriter::new();
    write_header(&mut w, 8, 2);

    // Transform 1: colour indexing with a 4-entry palette (width_bits = 2).
    w.push(1, 1); // a transform follows
    w.push(3, 2); // type 3: colour indexing
    w.push(3, 8); // table_size - 1 = 3 → 4 entries

    // Palette sub-image, 4×1: per-channel deltas that accumulate to
    // black, red, yellow, white.
    let deltas: [[u32; 4]; 4] = [
        [0xFF, 0x00, 0x00, 0x00], // alpha, red, green, blue
        [0x00, 0xFF, 0x00, 0x00],
        [0x00, 0x00, 0xFF, 0x00],
        [0x00, 0x00, 0x00, 0xFF],
    ];
    w.push(0, 1); // no colour cache in the sub-stream
    write_simple_pair(&mut w, 0, 255); // green
    write_simple_pair(&mut w, 0, 255); // red
    write_simple_pair(&mut w, 0, 255); // blue
    write_simple_pair(&mut w, 0, 255); // alpha
    write_simple(&mut w, 0); // distance
    for delta in deltas {
        // Per pixel the read order is green, red, blue, alpha.
        w.push(u32::from(delta[2] != 0), 1);
        w.push(u32::from(delta[1] != 0), 1);
        w.push(u32::from(delta[3] != 0), 1);
        w.push(u32::from(delta[0] != 0), 1);
    }

    // Transform 2: predictor read *after* the palette, so its width is 2, not 8.
    w.push(1, 1); // a transform follows
    w.push(0, 2); // type 0: predictor
    w.push(0, 3); // size_bits = 2 → sub image ceil(2/4) × ceil(2/4) = 1×1

    // Predictor sub-image, 1×1, mode 1 (left).
    w.push(0, 1); // no colour cache
    write_simple(&mut w, 1); // green = 1 → predictor mode 1
    write_simple(&mut w, 0); // red
    write_simple(&mut w, 0); // blue
    write_simple(&mut w, 0); // alpha
    write_simple(&mut w, 0); // distance

    w.push(0, 1); // no more transforms
    w.push(0, 1); // no colour cache
    w.push(0, 1); // no meta-prefix codes

    // Residuals for the 2×2 reduced image: 0xFF00E400, 0xFF00FF00, 0xFF005500,
    // 0xFF008800 after the predictor, with the packed indices in green.
    let residuals: [u32; 4] = [0x0000_E400, 0x0000_1B00, 0x0000_7100, 0x0000_3300];
    let mut green_lengths = vec![0u8; 256 + 24];
    for residual in residuals {
        green_lengths[((residual >> 8) & 0xff) as usize] = 2;
    }
    write_normal_code(&mut w, &green_lengths);
    write_simple(&mut w, 0); // red
    write_simple(&mut w, 0); // blue
    write_simple(&mut w, 0); // alpha
    write_simple(&mut w, 0); // distance

    // Canonical codes for the four green symbols, ascending: 0x1B → 0, 0x33 → 1,
    // 0x71 → 2, 0xE4 → 3, each two bits.
    for residual in residuals {
        let code = match (residual >> 8) & 0xff {
            0x1B => 0,
            0x33 => 1,
            0x71 => 2,
            _ => 3,
        };
        w.push_code(code, 2);
    }

    let bytes = vp8l_container(w.finish());
    let (width, height, data) = assert_oracle(&bytes);

    assert_eq!(
        (width, height),
        (8, 2),
        "palette expansion restores width 8"
    );

    let black = [0x00, 0x00, 0x00, 0xFF];
    let red = [0xFF, 0x00, 0x00, 0xFF];
    let yellow = [0xFF, 0xFF, 0x00, 0xFF];
    let white = [0xFF, 0xFF, 0xFF, 0xFF];
    let mut expected = Vec::new();
    for pixel in [
        black, red, yellow, white, white, white, white, white, // packed 0xE4, 0xFF
        red, red, red, red, black, yellow, black, yellow, // packed 0x55, 0x88
    ] {
        expected.extend_from_slice(&pixel);
    }
    assert_eq!(
        data, expected,
        "indices survive the predictor at reduced width"
    );
}

struct Bits<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Bits { data, position: 0 }
    }

    fn read(&mut self, count: u32) -> u32 {
        let mut value = 0;
        for i in 0..count {
            let byte = self.data[self.position >> 3];
            let bit = (byte >> (self.position & 7)) & 1;
            value |= u32::from(bit) << i;
            self.position += 1;
        }
        value
    }
}

fn transform_types(bytes: &[u8]) -> Vec<u32> {
    let stream = &bytes[20..];
    let mut bits = Bits::new(stream);
    assert_eq!(bits.read(8), 0x2f);
    let _width = bits.read(14);
    let _height = bits.read(14);
    let _alpha = bits.read(1);
    let _version = bits.read(3);
    let mut types = Vec::new();
    while bits.read(1) == 1 {
        types.push(bits.read(2));
    }
    types
}

#[test]
fn palette_fixture_uses_color_indexing_transform() {
    let types = transform_types(&fixture("palette.webp"));
    assert!(types.contains(&3), "palette.webp transforms: {types:?}");
}

#[test]
fn lossless_fixture_uses_at_least_one_transform() {
    let types = transform_types(&fixture("lossless.webp"));
    assert!(!types.is_empty(), "lossless.webp uses no transforms");
}
