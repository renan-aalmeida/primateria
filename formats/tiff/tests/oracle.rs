//! Differential tests against the `image` crate's TIFF codec.

use primateria_core::{
    DecodeContext, Decoder, EncodeOptions, Encoder, Error, Image, ImageBuffer, Limits, Object,
};
use primateria_format_tiff::{TiffDecoder, TiffEncoder};

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn our_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let object = TiffDecoder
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

/// `image` refuses Photometric YCbCr, so each YCbCr fixture is checked
/// against ffmpeg's decode of it, stored next to it as a plain RGBA TIFF that
/// `image` reads (see `regenerate_ffmpeg_fixtures`). The generator's files
/// match exactly. ffmpeg's own files declare ReferenceBlackWhite Y black = 15
/// while ffmpeg decodes them with black = 16; we follow the tag, which moves
/// dark and mid tones by up to 1.16 before rounding, so those allow a max of
/// 2 per channel and a mean of 1.0 over the RGB channels. Decoding them with
/// black = 16 instead gives max 1, mean 0.1.
#[test]
fn ycbcr_fixtures_match_the_ffmpeg_reference() {
    let cases = [
        ("tiff-ycbcr444-none.tif", 32, 24, 2, 1.0),
        ("tiff-ycbcr422-lzw.tif", 32, 24, 2, 1.0),
        ("tiff-ycbcr420-packbits.tif", 32, 24, 2, 1.0),
        ("tiff-ycbcr420-deflate.tif", 32, 24, 2, 1.0),
        ("tiff-ycbcr-defaults-lzw.tif", 16, 12, 0, 0.0),
        ("tiff-ycbcr-bt709-deflate.tif", 16, 12, 0, 0.0),
    ];
    for (name, width, height, max_allowed, mean_allowed) in cases {
        let bytes = fixture(name);
        assert!(
            image::load_from_memory(&bytes).is_err(),
            "{name}: the oracle now decodes YCbCr; compare against it instead"
        );
        let reference = fixture(&name.replace(".tif", "-ffmpeg-rgba.tif"));
        let (ref_width, ref_height, expected) = oracle_rgba(&reference);
        let (our_width, our_height, ours) = our_rgba(&bytes);
        assert_eq!((our_width, our_height), (width, height), "{name}: size");
        assert_eq!(
            (ref_width, ref_height),
            (width, height),
            "{name}: reference size"
        );

        let mut max = 0u8;
        let mut sum = 0u64;
        for (index, (&a, &b)) in ours.iter().zip(&expected).enumerate() {
            if index % 4 == 3 {
                assert_eq!((a, b), (255, 255), "{name}: alpha at {index}");
                continue;
            }
            max = max.max(a.abs_diff(b));
            sum += u64::from(a.abs_diff(b));
        }
        let mean = sum as f64 / (width * height * 3) as f64;
        eprintln!("{name}: max {max}, mean {mean:.3}");
        assert!(max <= max_allowed, "{name}: max diff {max}");
        assert!(mean <= mean_allowed, "{name}: mean diff {mean:.3}");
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
        .decode(&bytes, &DecodeContext::new(&Limits::default()))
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
    let buffer = ImageBuffer::new(
        width,
        height,
        primateria_core::PixelFormat::Rgb8,
        source.clone(),
    )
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
        primateria_core::PixelFormat::Rgba8,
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
        ..Limits::default()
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
        let _ = TiffDecoder.decode(&buffer, &DecodeContext::new(&limits));
    }
}

#[test]
fn feature_fixture_mutations_never_panic() {
    let limits = Limits {
        max_input_bytes: 16 * 1024,
        max_dimension: 256,
        max_pixels: 65_536,
        ..Limits::default()
    };
    let mut state = 0x9E37_79B9u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state
    };
    for name in [
        "tiff-rgb16-lzw.tif",
        "tiff-rgb16-big-endian.tif",
        "tiff-rgb8-predictor-lzw.tif",
        "tiff-rgb16-predictor-deflate-be.tif",
        "tiff-rgb8-tiled.tif",
        "tiff-rgba16-tiled-predictor-deflate-be.tif",
        "tiff-rgb8-planar-lzw.tif",
        "tiff-rgb16-planar-tiled-predictor-packbits.tif",
        "tiff-ycbcr420-packbits.tif",
        "tiff-ycbcr422-lzw.tif",
        "tiff-ycbcr-bt709-deflate.tif",
    ] {
        let original = fixture(name);
        for _ in 0..500 {
            let mut buffer = original.clone();
            // Bias half the mutations into the header and IFD, where the
            // geometry lives.
            for _ in 0..1 + next() % 8 {
                let span = if next() % 2 == 0 { 400 } else { buffer.len() };
                let index = (next() as usize) % span.min(buffer.len());
                buffer[index] = next() as u8;
            }
            // Must return Ok or Err, never panic.
            let _ = TiffDecoder.decode(&buffer, &DecodeContext::new(&limits));
        }
    }
}
