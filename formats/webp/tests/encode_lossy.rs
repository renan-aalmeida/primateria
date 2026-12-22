//! Lossy files our encoder writes: `image` must decode them to the same pixels as our
//! decoder, and those must be close to the source.

use primateria_core::{
    DecodeContext, Decoder, EncodeOptions, Encoder, Error, Image, ImageBuffer, Limits, Object,
};
use primateria_format_webp::{WebpDecoder, WebpEncoder};

fn encode(width: u32, height: u32, rgba: &[u8], quality: u8) -> Vec<u8> {
    let buffer = ImageBuffer::rgba8(width, height, rgba.to_vec()).expect("buffer");
    WebpEncoder
        .encode(
            &Object::Image(Image::new(buffer)),
            &EncodeOptions::default().with_quality(quality),
        )
        .expect("encode")
}

/// Our decoder's pixels, once the oracle has given the same.
fn decode(webp: &[u8], width: u32, height: u32) -> Vec<u8> {
    let object = WebpDecoder
        .decode(webp, &DecodeContext::new(&Limits::default()))
        .expect("decode");
    let ours = &object.as_image().expect("image").buffer;
    let oracle = image::load_from_memory(webp)
        .expect("oracle decodes our webp")
        .to_rgba8();
    assert_eq!((ours.width, ours.height), (width, height));
    assert_eq!(oracle.dimensions(), (width, height));
    assert!(
        ours.data == *oracle.as_raw(),
        "decoders differ at {width}x{height}"
    );
    ours.data.clone()
}

/// Soft shading with a hard edge and a little noise.
fn photo(width: u32, height: u32) -> Vec<u8> {
    let mut state = 1u32;
    let mut data = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let light = if x + y > width { 70 } else { 0 } + (x * x + y * y) / 900;
            for tint in [90, 60, 40] {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                data.push((tint + light + (state >> 30)).min(255) as u8);
            }
            data.push(255);
        }
    }
    data
}

fn noise(width: u32, height: u32) -> Vec<u8> {
    let mut state = 7u32;
    (0..width * height * 4)
        .map(|i| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            if i % 4 == 3 {
                255
            } else {
                (state >> 24) as u8
            }
        })
        .collect()
}

fn mean_error(a: &[u8], b: &[u8]) -> f64 {
    let sum: u64 = a
        .iter()
        .zip(b)
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    sum as f64 / a.len() as f64
}

#[test]
fn oracle_decodes_every_size_and_quality_alike() {
    for (width, height) in [(1, 1), (16, 16), (17, 33), (100, 3), (3, 100), (64, 48)] {
        for quality in [1, 30, 75, 100] {
            for source in [
                photo(width, height),
                noise(width, height),
                vec![255; (width * height * 4) as usize],
                [0, 0, 0, 255].repeat((width * height) as usize),
            ] {
                decode(&encode(width, height, &source, quality), width, height);
            }
        }
    }
}

#[test]
fn quality_trades_size_for_error() {
    let (width, height) = (200, 150);
    let source = photo(width, height);
    let mut last = (0, f64::MAX);
    for (quality, most) in [(10, 5.0), (50, 3.0), (75, 2.5), (95, 1.6)] {
        let webp = encode(width, height, &source, quality);
        let error = mean_error(&source, &decode(&webp, width, height));
        assert!(error < most, "quality {quality}: mean error {error}");
        assert!(webp.len() > last.0 && error < last.1, "quality {quality}");
        last = (webp.len(), error);
    }
    let lossless = WebpEncoder
        .encode(
            &Object::Image(Image::new(
                ImageBuffer::rgba8(width, height, source).unwrap(),
            )),
            &EncodeOptions::default(),
        )
        .unwrap();
    assert!(last.0 * 2 < lossless.len());
}

#[test]
fn alpha_is_kept_exactly() {
    let (width, height) = (37, 29);
    let mut source = photo(width, height);
    for (i, pixel) in source.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        pixel[3] = (i * 5 % 256) as u8;
    }
    let webp = encode(width, height, &source, 60);
    assert_eq!(&webp[12..16], b"VP8X");
    let decoded = decode(&webp, width, height);
    let alpha = |data: &[u8]| data.iter().skip(3).step_by(4).copied().collect::<Vec<u8>>();
    assert_eq!(alpha(&decoded), alpha(&source));
}

#[test]
fn hidden_colours_do_not_tint_visible_ones() {
    // Red on the left, transparent green on the right; the edge splits 2x2 pixels.
    let (width, height) = (33, 16);
    let source: Vec<u8> = (0..width * height)
        .flat_map(|i| match i % width {
            0..17 => [255, 0, 0, 255],
            _ => [0, 255, 0, 0],
        })
        .collect();
    let decoded = decode(&encode(width, height, &source, 100), width, height);
    let edge = &decoded[16 * 4..17 * 4];
    assert!(edge[0] > 200 && edge[1] < 80, "{edge:?}");
}

#[test]
fn metadata_goes_along() {
    let mut image = Image::new(ImageBuffer::rgba8(8, 8, photo(8, 8)).unwrap());
    image.meta.exif = Some(b"MM\0*\0\0\0\x08\0\0\0\0\0\0".to_vec());
    let exif = image.meta.exif.clone();
    let webp = WebpEncoder
        .encode(
            &Object::Image(image),
            &EncodeOptions::default().with_quality(80),
        )
        .unwrap();
    let decoded = WebpDecoder
        .decode(&webp, &DecodeContext::new(&Limits::default()))
        .unwrap();
    assert_eq!(decoded.as_image().unwrap().meta.exif, exif);
}

#[test]
fn a_side_over_16383_is_refused() {
    let wide = |width: u32| {
        let buffer = ImageBuffer::rgba8(width, 1, vec![9; width as usize * 4]).unwrap();
        WebpEncoder.encode(
            &Object::Image(Image::new(buffer)),
            &EncodeOptions::default().with_quality(50),
        )
    };
    assert!(wide(16_383).is_ok());
    assert!(matches!(
        wide(16_384),
        Err(Error::LimitExceeded("webp: dimension"))
    ));
}
