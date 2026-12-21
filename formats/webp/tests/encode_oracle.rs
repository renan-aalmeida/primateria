//! Differential tests: `image` decodes the WebP our encoder writes.

use primateria_core::{EncodeOptions, Encoder, Image, ImageBuffer, Object};
use primateria_format_png::PngEncoder;
use primateria_format_webp::WebpEncoder;

fn encode(width: u32, height: u32, data: &[u8]) -> Vec<u8> {
    let buffer = ImageBuffer::rgba8(width, height, data.to_vec()).expect("buffer");
    let obj = Object::Image(Image::new(buffer));
    WebpEncoder
        .encode(&obj, &EncodeOptions::default())
        .expect("encode")
}

fn png_len(width: u32, height: u32, data: &[u8]) -> usize {
    let buffer = ImageBuffer::rgba8(width, height, data.to_vec()).expect("buffer");
    PngEncoder
        .encode(
            &Object::Image(Image::new(buffer)),
            &EncodeOptions::default(),
        )
        .expect("png")
        .len()
}

fn assert_matches_source(width: u32, height: u32, data: &[u8]) {
    let webp = encode(width, height, data);
    assert_eq!(&webp[0..4], b"RIFF");
    assert_eq!(&webp[8..12], b"WEBP");
    assert_eq!(&webp[12..16], b"VP8L");

    let decoded = image::load_from_memory(&webp)
        .expect("oracle decodes our webp")
        .to_rgba8();
    assert_eq!(decoded.width(), width);
    assert_eq!(decoded.height(), height);
    assert_eq!(decoded.as_raw().as_slice(), data);
}

#[test]
fn flat_colour_matches_oracle() {
    let (width, height) = (24u32, 17u32);
    let mut data = Vec::new();
    for _ in 0..width * height {
        data.extend_from_slice(&[200, 30, 40, 255]);
    }
    assert_matches_source(width, height, &data);
}

#[test]
fn gradient_matches_oracle() {
    let (width, height) = (32u32, 24u32);
    let mut data = Vec::new();
    for y in 0..height {
        for x in 0..width {
            data.extend_from_slice(&[(x * 8) as u8, (y * 10) as u8, ((x + y) * 4) as u8, 255]);
        }
    }
    assert_matches_source(width, height, &data);
}

#[test]
fn repeating_texture_matches_oracle() {
    let (width, height) = (32u32, 32u32);
    let mut data = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let px = x % 8;
            let py = y % 8;
            data.extend_from_slice(&[
                (px * 30) as u8,
                (py * 30) as u8,
                ((px + py) * 15) as u8,
                255,
            ]);
        }
    }
    assert_matches_source(width, height, &data);
}

#[test]
fn alpha_channel_matches_oracle() {
    let (width, height) = (16u32, 16u32);
    let mut data = Vec::new();
    for y in 0..height {
        for x in 0..width {
            data.extend_from_slice(&[(x * 16) as u8, (y * 16) as u8, 128, ((x + y) * 8) as u8]);
        }
    }
    assert_matches_source(width, height, &data);
}

#[test]
fn photo_like_image_matches_oracle_and_is_smaller_than_png() {
    // Soft shading shared by the three channels, plus a little sensor-like noise.
    let (width, height) = (200u32, 150u32);
    let mut state = 1u32;
    let mut data = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let light = x * y / 300 + (x * x + y * y) / 900;
            for tint in [90, 60, 40] {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                data.push((tint + light + (state >> 30)) as u8);
            }
            data.push(255);
        }
    }
    assert_matches_source(width, height, &data);
    let (webp, png) = (
        encode(width, height, &data).len(),
        png_len(width, height, &data),
    );
    assert!(webp <= png, "webp {webp} bytes, png {png} bytes");
}
