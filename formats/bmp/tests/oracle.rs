//! Differential tests against the `image` crate's BMP codec.

use primateria_core::{
    DecodeContext, Decoder, EncodeOptions, Encoder, Image, ImageBuffer, Limits, Object,
};
use primateria_format_bmp::{BmpDecoder, BmpEncoder};

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn our_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let object = BmpDecoder
        .decode(bytes, &DecodeContext::new(&Limits::default()))
        .expect("our decoder accepts the file");
    let image = object.as_image().expect("image object");
    (
        image.buffer.width,
        image.buffer.height,
        image.buffer.data.clone(),
    )
}

fn oracle_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let image = image::load_from_memory(bytes)
        .expect("oracle decodes the file")
        .to_rgba8();
    (image.width(), image.height(), image.as_raw().clone())
}

fn assert_same_as_oracle(name: &str) {
    let bytes = fixture(name);
    let (width, height, ours) = our_rgba(&bytes);
    let (oracle_width, oracle_height, oracle) = oracle_rgba(&bytes);
    assert_eq!(width, oracle_width, "{name}: width");
    assert_eq!(height, oracle_height, "{name}: height");
    assert_eq!(ours, oracle, "{name}: RGBA bytes");
}

fn le16(value: u16) -> [u8; 2] {
    value.to_le_bytes()
}

fn le32(value: u32) -> [u8; 4] {
    value.to_le_bytes()
}

/// A 40-byte `BITMAPINFOHEADER` file; `masks` and `palette` sit before pixels.
fn bmp_file(
    width: i32,
    height: i32,
    bpp: u16,
    compression: u32,
    palette: &[u8],
    masks: &[u8],
    pixels: &[u8],
) -> Vec<u8> {
    let offset = 14 + 40 + masks.len() + palette.len();
    let mut out = Vec::new();
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&le32((offset + pixels.len()) as u32));
    out.extend_from_slice(&le16(0));
    out.extend_from_slice(&le16(0));
    out.extend_from_slice(&le32(offset as u32));
    out.extend_from_slice(&le32(40));
    out.extend_from_slice(&(width as u32).to_le_bytes());
    out.extend_from_slice(&(height as u32).to_le_bytes());
    out.extend_from_slice(&le16(1));
    out.extend_from_slice(&le16(bpp));
    out.extend_from_slice(&le32(compression));
    out.extend_from_slice(&le32(pixels.len() as u32));
    out.extend_from_slice(&le32(0));
    out.extend_from_slice(&le32(0));
    out.extend_from_slice(&le32(0));
    out.extend_from_slice(&le32(0));
    out.extend_from_slice(masks);
    out.extend_from_slice(palette);
    out.extend_from_slice(pixels);
    out
}

/// BGRA palette bytes from RGB entries.
fn palette_bytes(entries: &[[u8; 3]]) -> Vec<u8> {
    entries
        .iter()
        .flat_map(|rgb| [rgb[2], rgb[1], rgb[0], 0])
        .collect()
}

fn assert_matches_oracle(bytes: &[u8]) {
    let (width, height, ours) = our_rgba(bytes);
    let (oracle_width, oracle_height, oracle) = oracle_rgba(bytes);
    assert_eq!(width, oracle_width);
    assert_eq!(height, oracle_height);
    assert_eq!(ours, oracle);
}

#[test]
fn decodes_image_rgba32_fixture() {
    let bytes = fixture("bmp-rgba32.bmp");
    assert_eq!(u32::from_le_bytes(bytes[10..14].try_into().unwrap()), 122);
    assert_same_as_oracle("bmp-rgba32.bmp");
    let (_, _, rgba) = our_rgba(&bytes);
    assert_eq!(rgba[3], 0, "alpha from the x ramp is preserved");
}

#[test]
fn decodes_image_rgb24_fixture() {
    assert_same_as_oracle("bmp-rgb24.bmp");
}

#[test]
fn decodes_image_palette8_fixture() {
    assert_same_as_oracle("bmp-palette8.bmp");
}

#[test]
fn decodes_hand_built_1bpp_palette() {
    let palette = palette_bytes(&[[255, 0, 0], [0, 255, 0]]);
    let pixels = [0b1010_0000, 0, 0, 0, 0b0100_0000, 0, 0, 0];
    let file = bmp_file(3, 2, 1, 0, &palette, &[], &pixels);
    assert_matches_oracle(&file);
    let (_, _, rgba) = our_rgba(&file);
    assert_eq!(&rgba[0..4], &[255, 0, 0, 255], "top row starts red");
    assert_eq!(&rgba[12..16], &[0, 255, 0, 255], "bottom row starts green");
}

#[test]
fn decodes_hand_built_16bpp_555() {
    let pixels = [0x00, 0x7C, 0xE0, 0x03];
    let file = bmp_file(2, 1, 16, 0, &[], &[], &pixels);
    assert_matches_oracle(&file);
    let (_, _, rgba) = our_rgba(&file);
    assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
    assert_eq!(&rgba[4..8], &[0, 255, 0, 255]);
}

#[test]
fn decodes_hand_built_16bpp_565() {
    let mut masks = Vec::new();
    masks.extend_from_slice(&le32(0xF800));
    masks.extend_from_slice(&le32(0x07E0));
    masks.extend_from_slice(&le32(0x001F));
    let pixels = [0x00, 0xF8, 0xE0, 0x07];
    let file = bmp_file(2, 1, 16, 3, &[], &masks, &pixels);
    assert_matches_oracle(&file);
    let (_, _, rgba) = our_rgba(&file);
    assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
    assert_eq!(&rgba[4..8], &[0, 255, 0, 255]);
}

#[test]
fn decodes_hand_built_top_down_24bpp() {
    let pixels = [
        30, 20, 10, 60, 50, 40, 0, 0, // first file row is the image top
        90, 80, 70, 120, 110, 100, 0, 0,
    ];
    let file = bmp_file(2, -2, 24, 0, &[], &[], &pixels);
    assert_matches_oracle(&file);
    let (_, _, rgba) = our_rgba(&file);
    assert_eq!(&rgba[0..4], &[10, 20, 30, 255]);
}

#[test]
fn decodes_hand_built_rle8() {
    let palette: Vec<[u8; 3]> = (0..=255u8)
        .map(|value| [value, value.wrapping_mul(2), 255 - value])
        .collect();
    let palette = palette_bytes(&palette);
    let mut stream = Vec::new();
    // Row 0 (bottom): a run of five index-0 pixels.
    stream.extend_from_slice(&[0x05, 0x00, 0x00, 0x00]);
    // Row 1: an absolute run of five literal pixels, padded to a word.
    stream.extend_from_slice(&[0x00, 0x05, 1, 2, 3, 4, 5, 0x00, 0x00, 0x00]);
    // Row 2: a run of five index-6 pixels, then end of bitmap.
    stream.extend_from_slice(&[0x05, 0x06, 0x00, 0x01]);
    let file = bmp_file(5, 3, 8, 1, &palette, &[], &stream);
    assert_matches_oracle(&file);
    let (_, _, rgba) = our_rgba(&file);
    assert_eq!(&rgba[0..4], &[6, 12, 249, 255], "top row uses index 6");
}

#[test]
fn decodes_hand_built_rle4() {
    let palette: Vec<[u8; 3]> = (0..16u8)
        .map(|value| [value, value.wrapping_mul(3), 255 - value])
        .collect();
    let palette = palette_bytes(&palette);
    let mut stream = Vec::new();
    // Row 0 (bottom): run of four alternating 1/1 nibbles.
    stream.extend_from_slice(&[0x04, 0x11, 0x00, 0x00]);
    // Row 1: absolute run of four pixels (2 bytes, no pad).
    stream.extend_from_slice(&[0x00, 0x04, 0x23, 0x45, 0x00, 0x00]);
    // Row 2: run of four alternating 6/7 nibbles.
    stream.extend_from_slice(&[0x04, 0x67, 0x00, 0x00]);
    // Row 3: run of four alternating 8/9 nibbles, then end of bitmap.
    stream.extend_from_slice(&[0x04, 0x89, 0x00, 0x01]);
    let file = bmp_file(4, 4, 4, 2, &palette, &[], &stream);
    assert_matches_oracle(&file);
    let (_, _, rgba) = our_rgba(&file);
    assert_eq!(&rgba[0..4], &[8, 24, 247, 255], "top row uses index 8");
}

fn gradient_rgba(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let r = (x * 255 / (width - 1)) as u8;
            let g = (y * 255 / (height - 1)) as u8;
            let b = (((x + y) * 255) / (width + height - 2)) as u8;
            let a = ((x * 7 + y * 3) % 256) as u8;
            data.extend_from_slice(&[r, g, b, a]);
        }
    }
    data
}

#[test]
fn encoder_round_trips_through_the_oracle() {
    let (width, height) = (48u32, 40u32);
    let source = gradient_rgba(width, height);
    let buffer = ImageBuffer::rgba8(width, height, source.clone()).unwrap();
    let object = Object::Image(Image::new(buffer));
    let bmp = BmpEncoder
        .encode(&object, &EncodeOptions::default())
        .expect("encode");
    assert_eq!(&bmp[..2], b"BM");
    assert_eq!(u32::from_le_bytes(bmp[10..14].try_into().unwrap()), 134);

    let decoded = image::load_from_memory(&bmp)
        .expect("oracle decodes our bmp")
        .to_rgba8();
    assert_eq!(decoded.width(), width);
    assert_eq!(decoded.height(), height);
    assert_eq!(decoded.as_raw().as_slice(), source.as_slice());
}

#[test]
fn image_decodes_our_rows_bottom_up() {
    let pixels = vec![
        1, 2, 3, 4, // top-left
        5, 6, 7, 8, // top-right
        9, 10, 11, 12, // bottom-left
        13, 14, 15, 16, // bottom-right
    ];
    let buffer = ImageBuffer::rgba8(2, 2, pixels.clone()).unwrap();
    let object = Object::Image(Image::new(buffer));
    let bmp = BmpEncoder
        .encode(&object, &EncodeOptions::default())
        .expect("encode");
    let decoded = image::load_from_memory(&bmp)
        .expect("oracle decodes our bmp")
        .to_rgba8();
    assert_eq!(decoded.width(), 2);
    assert_eq!(decoded.height(), 2);
    assert_eq!(decoded.as_raw().as_slice(), pixels.as_slice());
}

#[test]
fn random_buffers_never_panic() {
    let limits = Limits {
        max_input_bytes: 1024,
        max_dimension: 32,
        max_pixels: 1024,
        ..Limits::default()
    };
    let mut state = 0x1234_5678u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state
    };
    for _ in 0..1_000 {
        let length = 3 + (next() % 80) as usize;
        let mut buffer = vec![0u8; length];
        buffer[0] = b'B';
        buffer[1] = b'M';
        for byte in &mut buffer[2..] {
            *byte = next() as u8;
        }
        // Must return Ok or Err, never panic.
        let _ = BmpDecoder.decode(&buffer, &DecodeContext::new(&limits));
    }
}
