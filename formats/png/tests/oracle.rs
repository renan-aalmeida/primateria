//! Differential tests: the `image` crate decodes what our encoder writes.

use midas_core::{EncodeOptions, Encoder, Image, ImageBuffer, Object};
use midas_format_png::PngEncoder;

#[test]
fn image_decodes_our_png_to_the_same_rgba() {
    let width = 3u32;
    let height = 2u32;
    let data: Vec<u8> = vec![
        10, 20, 30, 255, 40, 50, 60, 128, 70, 80, 90, 0, 100, 110, 120, 64, 130, 140, 150, 255,
        160, 170, 180, 32,
    ];
    let buffer = ImageBuffer::rgba8(width, height, data.clone()).unwrap();
    let obj = Object::Image(Image::new(buffer));
    let png = PngEncoder
        .encode(&obj, &EncodeOptions::default())
        .expect("encode");
    let decoded = image::load_from_memory(&png)
        .expect("oracle decode")
        .to_rgba8();
    assert_eq!(decoded.width(), width);
    assert_eq!(decoded.height(), height);
    assert_eq!(decoded.as_raw().as_slice(), data.as_slice());
}

#[test]
fn alpha_is_preserved() {
    let data = vec![10, 20, 30, 40];
    let buffer = ImageBuffer::rgba8(1, 1, data.clone()).unwrap();
    let obj = Object::Image(Image::new(buffer));
    let png = PngEncoder
        .encode(&obj, &EncodeOptions::default())
        .expect("encode");
    let decoded = image::load_from_memory(&png)
        .expect("oracle decode")
        .to_rgba8();
    assert_eq!(decoded.as_raw().as_slice(), data.as_slice());
}
