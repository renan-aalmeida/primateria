//! Differential tests against the `image` crate's ICO codec.

use image::ImageFormat;
use midas_core::{
    Confidence, Decoder, EncodeOptions, Encoder, FormatId, Image, ImageBuffer, Limits, Object,
    PixelFormat, Probe, Registry, Result,
};
use midas_format_ico::{IcoDecoder, IcoEncoder, IcoProbe};

/// Every committed ICO fixture; see `src/fixture_gen.rs` for how each is made.
const FIXTURES: [&str; 9] = [
    "ico-png.ico",
    "ico-bmp32.ico",
    "ico-dib1.ico",
    "ico-dib4.ico",
    "ico-dib8.ico",
    "ico-dib24.ico",
    "ico-multi.ico",
    "ico-cursor.cur",
    "ico-256.ico",
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

/// ICO through the probe, PNG payloads through `png` (default: the real
/// `midas_format_png::PngDecoder`).
fn registry_with(png: Box<dyn Decoder>) -> Registry {
    let mut registry = Registry::new();
    registry
        .register_probe(FormatId::Ico, Box::new(IcoProbe))
        .register_decoder(FormatId::Ico, Box::new(IcoDecoder))
        .register_decoder(FormatId::Png, png);
    registry
}

fn registry() -> Registry {
    registry_with(Box::new(midas_format_png::PngDecoder))
}

fn decode(registry: &Registry, bytes: &[u8], limits: &Limits) -> Result<Image> {
    let object = registry.decode(bytes, limits)?;
    Ok(object.as_image().expect("image object").clone())
}

fn ours(bytes: &[u8]) -> ImageBuffer {
    decode(&registry(), bytes, &Limits::default())
        .expect("our decoder accepts the file")
        .buffer
}

fn oracle(bytes: &[u8]) -> image::RgbaImage {
    image::load_from_memory_with_format(bytes, ImageFormat::Ico)
        .expect("oracle decodes the file")
        .to_rgba8()
}

#[test]
fn every_fixture_matches_the_oracle_exactly() {
    for name in FIXTURES {
        let bytes = fixture(name);
        let (ours, oracle) = (ours(&bytes), oracle(&bytes));
        assert_eq!(ours.format, PixelFormat::Rgba8, "{name}");
        assert_eq!((ours.width, ours.height), oracle.dimensions(), "{name}");
        assert_eq!(ours.data, oracle.as_raw().as_slice(), "{name}");
    }
}

#[test]
fn fixtures_cover_what_they_claim() {
    let alphas = |name: &str| {
        let mut alphas: Vec<u8> = ours(&fixture(name)).data.chunks(4).map(|p| p[3]).collect();
        alphas.sort_unstable();
        alphas.dedup();
        alphas
    };
    for name in FIXTURES {
        assert_eq!(
            IcoProbe.probe(&fixture(name)),
            Confidence::Certain,
            "{name}"
        );
    }
    // ffmpeg's 32-bpp files carry alpha 128 and an all-zero AND mask.
    assert_eq!(alphas("ico-png.ico"), [128]);
    assert_eq!(alphas("ico-bmp32.ico"), [128]);
    // Below 32 bpp the AND mask punches holes into opaque pixels.
    for name in [
        "ico-dib1.ico",
        "ico-dib4.ico",
        "ico-dib8.ico",
        "ico-dib24.ico",
        "ico-256.ico",
    ] {
        assert_eq!(alphas(name), [0, 255], "{name}");
    }
    assert!(alphas("ico-cursor.cur").len() > 100);
    assert_eq!(&fixture("ico-cursor.cur")[2..4], &[2, 0], "type 2: cursor");

    let multi = ours(&fixture("ico-multi.ico"));
    assert_eq!(
        (multi.width, multi.height),
        (48, 48),
        "the middle entry wins"
    );
    let big = fixture("ico-256.ico");
    assert_eq!(&big[6..8], &[0, 0], "256 is stored as 0");
    assert_eq!(ours(&big).width, 256);
}

fn gradient(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let alpha = if (x * 3 + y) % 11 == 0 {
                0
            } else {
                (x * 7 + y * 3) % 256
            };
            data.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, 77, alpha as u8]);
        }
    }
    data
}

#[test]
fn the_oracle_reads_our_encoder_output_exactly() {
    for (width, height) in [(1, 1), (48, 40), (33, 1), (256, 256)] {
        let source = gradient(width, height);
        let buffer = ImageBuffer::rgba8(width, height, source.clone()).unwrap();
        let ico = IcoEncoder
            .encode(
                &Object::Image(Image::new(buffer)),
                &EncodeOptions::default(),
            )
            .expect("encode");
        let decoded = oracle(&ico);
        assert_eq!(decoded.dimensions(), (width, height));
        assert_eq!(
            decoded.as_raw().as_slice(),
            source.as_slice(),
            "{width}x{height}"
        );
    }
}
