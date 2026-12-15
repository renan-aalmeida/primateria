//! Differential tests against the `image` crate's TIFF codec.

use midas_core::{Decoder, EncodeOptions, Encoder, Error, Image, ImageBuffer, Limits, Object};
use midas_format_tiff::{TiffDecoder, TiffEncoder};

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn our_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let object = TiffDecoder
        .decode(bytes, &Limits::default())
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

#[test]
fn every_fixture_matches_the_oracle() {
    let cases = [
        ("tiff-rgb8-none.tif", 8, 6),
        ("tiff-rgba8-none.tif", 8, 6),
        ("tiff-gray8-none.tif", 8, 6),
        ("tiff-gray8-white-is-zero.tif", 8, 6),
        // `image` 0.25's TIFF adapter rejects RGBPalette, and classifies a
        // two-sample gray file without `ExtraSamples` as an unknown multiband
        // colour type. Those two fixtures are pinned against their known
        // content below instead.
        ("tiff-rgb8-lzw.tif", 40, 20),
        ("tiff-rgb8-packbits.tif", 8, 6),
        ("tiff-rgb8-deflate.tif", 8, 6),
        ("tiff-rgb8-big-endian.tif", 8, 6),
        ("tiff-multipage.tif", 8, 6),
        ("tiff-rgb16-lzw.tif", 32, 24),
        ("tiff-rgb16-deflate.tif", 32, 24),
        ("tiff-rgb16-packbits.tif", 32, 24),
        ("tiff-rgba16-none.tif", 32, 24),
        ("tiff-gray16-none.tif", 32, 24),
        ("tiff-rgb16-big-endian.tif", 8, 6),
        ("tiff-gray16-white-is-zero-be.tif", 8, 6),
        ("tiff-rgb8-predictor-none.tif", 16, 12),
        ("tiff-rgb8-predictor-lzw.tif", 16, 12),
        ("tiff-rgb8-predictor-deflate.tif", 16, 12),
        ("tiff-rgb8-predictor-packbits.tif", 16, 12),
        ("tiff-rgb16-predictor-none-be.tif", 16, 12),
        ("tiff-rgb16-predictor-lzw.tif", 16, 12),
        ("tiff-rgb16-predictor-deflate-be.tif", 16, 12),
        ("tiff-rgb16-predictor-packbits.tif", 16, 12),
        ("tiff-rgb8-tiled.tif", 40, 20),
        ("tiff-rgba16-tiled-predictor-deflate-be.tif", 40, 20),
        ("tiff-rgb8-planar-lzw.tif", 16, 12),
        ("tiff-rgb16-planar-tiled-predictor-packbits.tif", 40, 16),
    ];
    for (name, width, height) in cases {
        let bytes = fixture(name);
        let (our_width, our_height, ours) = our_rgba(&bytes);
        let (oracle_width, oracle_height, oracle) = oracle_rgba(&bytes);
        assert_eq!(our_width, width, "{name}: width");
        assert_eq!(our_height, height, "{name}: height");
        assert_eq!(our_width, oracle_width, "{name}: oracle width");
        assert_eq!(our_height, oracle_height, "{name}: oracle height");
        assert_eq!(ours, oracle, "{name}: RGBA bytes");
    }
}

#[test]
fn every_sixteen_bit_value_rounds_like_the_oracle() {
    let values: Vec<u16> = (0..=u16::MAX).collect();
    let gray =
        image::ImageBuffer::<image::Luma<u16>, _>::from_raw(256, 256, values).expect("buffer");
    let mut tiff = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageLuma16(gray)
        .write_to(&mut tiff, image::ImageFormat::Tiff)
        .expect("encode");
    let bytes = tiff.into_inner();
    assert_eq!(our_rgba(&bytes), oracle_rgba(&bytes));
}

#[test]
fn gray_alpha_fixture_decodes_to_expected_rgba() {
    // Two samples without ExtraSamples: the second sample is the alpha byte.
    // The fixture pixel content is pinned in `fixture_gen`.
    let bytes = fixture("tiff-gray8-alpha.tif");
    let (width, height, ours) = our_rgba(&bytes);
    assert_eq!((width, height), (8, 6));
    let mut expected = Vec::with_capacity((8 * 6 * 4) as usize);
    for y in 0..6u32 {
        for x in 0..8u32 {
            let gray = ((x * 255 / 7 + y * 255 / 5) / 2) as u8;
            let alpha = ((x * 13 + y * 29) % 256) as u8;
            expected.extend_from_slice(&[gray, gray, gray, alpha]);
        }
    }
    assert_eq!(ours, expected);
}

#[test]
fn palette_fixture_decodes_to_expected_rgba() {
    // The ColorMap is r = g = b = (i << 8) | (255 - i), so the high byte is
    // `i` while the low byte is `255 - i`; the decoder must use the high byte.
    // The pixel at (x, y) is the index (x * 17 + y * 31) % 256.
    let bytes = fixture("tiff-palette8-none.tif");
    let (width, height, ours) = our_rgba(&bytes);
    assert_eq!((width, height), (8, 6));
    let mut expected = Vec::with_capacity((8 * 6 * 4) as usize);
    for y in 0..6u32 {
        for x in 0..8u32 {
            let index = ((x * 17 + y * 31) % 256) as u8;
            expected.extend_from_slice(&[index, index, index, 255]);
        }
    }
    assert_eq!(ours, expected);
}

#[test]
fn bigtiff_fixture_is_unsupported() {
    let bytes = fixture("tiff-bigtiff.tif");
    let error = TiffDecoder
        .decode(&bytes, &Limits::default())
        .expect_err("BigTIFF is unsupported");
    assert!(matches!(error, Error::UnsupportedFeature("tiff: BigTIFF")));
}

fn rgb_gradient(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            data.push((x * 255 / (width - 1)) as u8);
            data.push((y * 255 / (height - 1)) as u8);
            data.push(((x + y) * 255 / (width + height - 2)) as u8);
        }
    }
    data
}

fn rgba_gradient(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            data.push((x * 255 / (width - 1)) as u8);
            data.push((y * 255 / (height - 1)) as u8);
            data.push(((x + y) * 255 / (width + height - 2)) as u8);
            data.push(((x * 7 + y * 3) % 256) as u8);
        }
    }
    data
}

#[test]
fn encoder_rgb8_output_decodes_in_the_oracle() {
    let (width, height) = (48u32, 40u32);
    let source = rgb_gradient(width, height);
    let buffer = ImageBuffer::new(width, height, midas_core::PixelFormat::Rgb8, source.clone())
        .expect("buffer");
    let object = Object::Image(Image::new(buffer));
    let tiff = TiffEncoder
        .encode(&object, &EncodeOptions::default())
        .expect("encode");
    assert_eq!(&tiff[..2], b"II");

    let decoded = image::load_from_memory(&tiff)
        .expect("oracle decodes our tiff")
        .to_rgba8();
    assert_eq!(decoded.width(), width);
    assert_eq!(decoded.height(), height);
    let expected: Vec<u8> = source
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
        .collect();
    assert_eq!(decoded.as_raw(), &expected);
}

#[test]
fn encoder_rgba8_output_decodes_in_the_oracle() {
    let (width, height) = (48u32, 40u32);
    let source = rgba_gradient(width, height);
    let buffer = ImageBuffer::new(
        width,
        height,
        midas_core::PixelFormat::Rgba8,
        source.clone(),
    )
    .expect("buffer");
    let object = Object::Image(Image::new(buffer));
    let tiff = TiffEncoder
        .encode(&object, &EncodeOptions::default())
        .expect("encode");

    let decoded = image::load_from_memory(&tiff)
        .expect("oracle decodes our tiff")
        .to_rgba8();
    assert_eq!(decoded.width(), width);
    assert_eq!(decoded.height(), height);
    assert_eq!(decoded.as_raw().as_slice(), source.as_slice());
}

#[test]
fn random_mutations_never_panic() {
    let original = fixture("tiff-rgb8-none.tif");
    let limits = Limits {
        max_input_bytes: 4096,
        max_dimension: 64,
        max_pixels: 4096,
    };
    let mut state = 0x1234_5678u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state
    };
    for _ in 0..1_000 {
        let mut buffer = original.clone();
        let mutations = 1 + (next() % 8) as usize;
        for _ in 0..mutations {
            let index = (next() as usize) % buffer.len();
            buffer[index] = next() as u8;
        }
        // Must return Ok or Err, never panic.
        let _ = TiffDecoder.decode(&buffer, &limits);
    }
}
