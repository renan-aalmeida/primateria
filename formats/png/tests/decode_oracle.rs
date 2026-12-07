//! Differential tests: our decoder and `image` agree on PNGs written by `image`.

use image::ImageEncoder;
use midas_core::{Decoder, Limits};
use midas_format_png::PngDecoder;

fn encode(width: u32, height: u32, data: &[u8], colour: image::ExtendedColorType) -> Vec<u8> {
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(data, width, height, colour)
        .expect("image writes png");
    png
}

fn assert_matches_oracle(png: &[u8]) {
    let object = PngDecoder
        .decode(png, &Limits::default())
        .expect("our decoder");
    let image = object.as_image().expect("image object");
    let ours = image.buffer.data.clone();

    let oracle = image::load_from_memory(png)
        .expect("oracle decode")
        .to_rgba8();
    assert_eq!(image.buffer.width, oracle.width());
    assert_eq!(image.buffer.height, oracle.height());
    assert_eq!(ours, oracle.as_raw().as_slice());
}

#[test]
fn rgba8_pattern_matches_oracle() {
    let width = 8u32;
    let height = 8u32;
    let mut data = Vec::new();
    for y in 0..height {
        for x in 0..width {
            data.extend_from_slice(&[
                (x * 31) as u8,
                (y * 29) as u8,
                ((x + y) * 17) as u8,
                255 - (x * y * 3) as u8,
            ]);
        }
    }
    assert_matches_oracle(&encode(
        width,
        height,
        &data,
        image::ExtendedColorType::Rgba8,
    ));
    assert_matches_oracle(&encode(
        1,
        1,
        &[9, 8, 7, 6],
        image::ExtendedColorType::Rgba8,
    ));
}

#[test]
fn rgb8_pattern_matches_oracle() {
    let width = 8u32;
    let height = 8u32;
    let mut data = Vec::new();
    for y in 0..height {
        for x in 0..width {
            data.extend_from_slice(&[(x * 31) as u8, (y * 29) as u8, ((x + y) * 17) as u8]);
        }
    }
    assert_matches_oracle(&encode(
        width,
        height,
        &data,
        image::ExtendedColorType::Rgb8,
    ));
    assert_matches_oracle(&encode(1, 1, &[9, 8, 7], image::ExtendedColorType::Rgb8));
}

#[test]
fn luma8_pattern_matches_oracle() {
    let width = 8u32;
    let height = 8u32;
    let data: Vec<u8> = (0..width * height)
        .map(|i| (i.wrapping_mul(37) & 0xFF) as u8)
        .collect();
    assert_matches_oracle(&encode(width, height, &data, image::ExtendedColorType::L8));
    assert_matches_oracle(&encode(1, 1, &[200], image::ExtendedColorType::L8));
}

#[test]
fn luma_alpha8_pattern_matches_oracle() {
    let width = 8u32;
    let height = 8u32;
    let mut data = Vec::new();
    for i in 0..width * height {
        data.push((i.wrapping_mul(37) & 0xFF) as u8);
        data.push((255u32.wrapping_sub(i.wrapping_mul(11))) as u8);
    }
    assert_matches_oracle(&encode(width, height, &data, image::ExtendedColorType::La8));
    assert_matches_oracle(&encode(1, 1, &[200, 100], image::ExtendedColorType::La8));
}
