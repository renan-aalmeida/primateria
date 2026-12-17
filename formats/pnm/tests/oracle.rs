//! Differential tests against the `image` crate's PNM codec, plus hostile
//! input over every fixture.

use image::ImageFormat;
use primateria_core::{
    ColorSpace, DecodeContext, Decoder, EncodeOptions, Encoder, Image, ImageBuffer, Limits, Object,
    PixelFormat,
};
use primateria_format_pnm::{PnmDecoder, PnmEncoder};

/// ffmpeg files and hand-built files (see `src/fixture_gen.rs`), with the
/// pixel format the decoder must return.
const FIXTURES: [(&str, PixelFormat); 12] = [
    ("pnm-p1-plain.pbm", PixelFormat::Gray8),
    ("pnm-p2-plain.pgm", PixelFormat::Gray8),
    ("pnm-p3-plain.ppm", PixelFormat::Rgb8),
    ("pnm-p4.pbm", PixelFormat::Gray8),
    ("pnm-p5.pgm", PixelFormat::Gray8),
    ("pnm-p5-16bit.pgm", PixelFormat::Gray8),
    ("pnm-p5-maxval1000.pgm", PixelFormat::Gray8),
    ("pnm-p6.ppm", PixelFormat::Rgb8),
    ("pnm-p6-16bit.ppm", PixelFormat::Rgb8),
    ("pnm-p7-graya.pam", PixelFormat::GrayAlpha8),
    ("pnm-p7-rgba.pam", PixelFormat::Rgba8),
    ("pnm-concat.ppm", PixelFormat::Rgb8),
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn ours(bytes: &[u8]) -> Image {
    let object = PnmDecoder
        .decode(bytes, &DecodeContext::new(&Limits::default()))
        .expect("our decoder accepts the file");
    object.as_image().expect("image object").clone()
}

fn our_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let image = ours(bytes);
    let rgba = image.buffer.to_format(PixelFormat::Rgba8).unwrap();
    (rgba.width, rgba.height, rgba.data.clone())
}

fn oracle(bytes: &[u8]) -> image::DynamicImage {
    image::load_from_memory_with_format(bytes, ImageFormat::Pnm).expect("oracle decodes the file")
}

fn oracle_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let image = oracle(bytes).to_rgba8();
    (image.width(), image.height(), image.into_raw())
}

#[test]
fn every_fixture_matches_the_oracle_exactly() {
    for (name, format) in FIXTURES {
        let bytes = fixture(name);
        let image = ours(&bytes);
        assert_eq!(image.buffer.format, format, "{name}: pixel format");
        let gray = matches!(format, PixelFormat::Gray8 | PixelFormat::GrayAlpha8);
        let color = if gray {
            ColorSpace::Gray
        } else {
            ColorSpace::Srgb
        };
        assert_eq!(image.color, color, "{name}: colour space");
        assert_eq!(our_rgba(&bytes), oracle_rgba(&bytes), "{name}: RGBA bytes");
    }
}

#[test]
fn fixtures_hold_what_they_claim() {
    // P1: row 0 is `10101`, 1 is black.
    let p1 = ours(&fixture("pnm-p1-plain.pbm"));
    assert_eq!(&p1.buffer.data[..5], &[0, 255, 0, 255, 0]);
    // P2: 0..=15 at maxval 15 step by 17.
    let p2 = ours(&fixture("pnm-p2-plain.pgm"));
    assert_eq!(p2.buffer.data, (0..16).map(|v| v * 17).collect::<Vec<u8>>());
    // P3, maxval 100: 10, 30, 70, 90 are exact halves and round up.
    let p3 = ours(&fixture("pnm-p3-plain.ppm"));
    assert_eq!(&p3.buffer.data[9..12], &[26, 77, 179]);
    assert_eq!(p3.buffer.data[12], 230);
    // maxval 1000 spans 0..=255.
    let wide = ours(&fixture("pnm-p5-maxval1000.pgm"));
    assert_eq!((wide.buffer.data[0], wide.buffer.data[1023]), (0, 255));
    // The first of two concatenated images: 2x2 red, green, blue, black.
    let concat = ours(&fixture("pnm-concat.ppm"));
    assert_eq!((concat.buffer.width, concat.buffer.height), (2, 2));
    assert_eq!(
        concat.buffer.data,
        [255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0]
    );
    // 60 wide: every P4 row carries 4 padding bits.
    assert_eq!(ours(&fixture("pnm-p4.pbm")).buffer.width, 60);
    // The 16-bit greymap holds values that are not multiples of 257.
    let raw = fixture("pnm-p5-16bit.pgm");
    let body = &raw[raw.len() - 64 * 48 * 2..];
    assert!(body
        .as_chunks::<2>()
        .0
        .iter()
        .any(|pair| u16::from_be_bytes(*pair) % 257 != 0));
}

#[test]
fn hand_built_pam_tuple_types_match_the_oracle() {
    for (depth, maxval, tupltype, raster) in [
        (1, 1, "BLACKANDWHITE", &[0u8, 1, 1, 0][..]),
        (2, 1, "BLACKANDWHITE_ALPHA", &[0, 1, 1, 0, 1, 1, 0, 0]),
        (1, 255, "GRAYSCALE", &[0, 64, 128, 255]),
        (
            2,
            255,
            "GRAYSCALE_ALPHA",
            &[0, 255, 64, 128, 128, 64, 255, 0],
        ),
        (1, 1000, "GRAYSCALE", &[0, 0, 1, 244, 3, 231, 3, 232]),
        (3, 15, "RGB", &[0, 1, 2, 3, 4, 5, 6, 7, 8, 13, 14, 15]),
    ] {
        let header = format!(
            "P7\nWIDTH 2\nHEIGHT 2\nDEPTH {depth}\nMAXVAL {maxval}\nTUPLTYPE {tupltype}\nENDHDR\n"
        );
        let bytes = [header.as_bytes(), raster].concat();
        assert_eq!(our_rgba(&bytes), oracle_rgba(&bytes), "{tupltype}");
    }
}

#[test]
fn raw_bitmap_padding_matches_the_oracle() {
    let bytes = b"P4\n10 2\n\x80\x40\x7F\xBF";
    assert_eq!(our_rgba(bytes), oracle_rgba(bytes));
}

/// `image` scales maxval 2..=254 with `f32` and maxval 256..=65534 to 16
/// bits first, so it can round an exact half down where `(v * 255 + maxval /
/// 2) / maxval` rounds it up. At maxval 14, v = 7 is 127.5: Primateria gives 128,
/// `image` 127. At maxval 255, 1000 and 65535 (the fixtures) they agree.
#[test]
fn documented_rounding_difference_at_maxval_14() {
    let bytes = b"P2 2 1 14\n7 14\n";
    assert_eq!(ours(bytes).buffer.data, [128, 255]);
    assert_eq!(oracle(bytes).to_luma8().into_raw(), [127, 255]);
}

fn encode(format: PixelFormat, width: u32, height: u32, data: &[u8]) -> Vec<u8> {
    let buffer = ImageBuffer::new(width, height, format, data.to_vec()).unwrap();
    PnmEncoder
        .encode(
            &Object::Image(Image::new(buffer)),
            &EncodeOptions::default(),
        )
        .expect("encode")
}

fn pattern(len: usize, seed: u32) -> Vec<u8> {
    (0..len as u32)
        .map(|index| (index.wrapping_mul(seed) >> 3) as u8)
        .collect()
}

#[test]
fn the_oracle_reads_our_encoder_output_back() {
    let (width, height) = (13u32, 7u32);
    let pixels = (width * height) as usize;
    let opaque = |mut data: Vec<u8>, channels: usize| {
        data.iter_mut()
            .skip(channels - 1)
            .step_by(channels)
            .for_each(|alpha| *alpha = 255);
        data
    };
    for (format, data, magic) in [
        (PixelFormat::Gray8, pattern(pixels, 37), "P5"),
        (PixelFormat::Rgb8, pattern(pixels * 3, 41), "P6"),
        (PixelFormat::GrayAlpha8, pattern(pixels * 2, 43), "P7"),
        (PixelFormat::Rgba8, pattern(pixels * 4, 47), "P7"),
        (
            PixelFormat::GrayAlpha8,
            opaque(pattern(pixels * 2, 53), 2),
            "P5",
        ),
        (PixelFormat::Rgba8, opaque(pattern(pixels * 4, 59), 4), "P6"),
    ] {
        let encoded = encode(format, width, height, &data);
        assert_eq!(&encoded[..2], magic.as_bytes(), "{format:?}");
        let source = ImageBuffer::new(width, height, format, data)
            .unwrap()
            .to_format(PixelFormat::Rgba8)
            .unwrap()
            .data
            .clone();
        assert_eq!(
            oracle_rgba(&encoded),
            (width, height, source),
            "{format:?} as {magic}"
        );
    }
}

#[test]
fn every_prefix_of_every_fixture_decodes_without_panicking() {
    let limits = Limits::default();
    for (name, _) in FIXTURES {
        let bytes = fixture(name);
        for end in 0..=bytes.len() {
            // Ok or Err, never a panic.
            let _ = PnmDecoder.decode(&bytes[..end], &DecodeContext::new(&limits));
        }
    }
}

#[test]
fn mutated_fixture_headers_never_panic() {
    let limits = Limits {
        max_input_bytes: 1024,
        max_dimension: 64,
        max_pixels: 4096,
        ..Limits::default()
    };
    let mut state = 0x1234_5678u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state
    };
    // Mostly bytes that headers and plain rasters are made of, so parsing gets deep.
    let alphabet = b"0123456789 \n\t\r#\x0b9999999999\x00\xFF";
    for (name, _) in FIXTURES {
        let bytes = fixture(name);
        let base = &bytes[..bytes.len().min(256)];
        for _ in 0..2_000 {
            let mut buffer = base.to_vec();
            for _ in 0..1 + next() % 3 {
                let at = 2 + next() as usize % (buffer.len() - 2);
                buffer[at] = if next() % 4 == 0 {
                    next() as u8
                } else {
                    alphabet[next() as usize % alphabet.len()]
                };
            }
            let end = buffer.len() - next() as usize % 8;
            let _ = PnmDecoder.decode(&buffer[..end], &DecodeContext::new(&limits));
        }
    }
}
