//! Differential tests: the `image` crate decodes what our encoder writes.

use primateria_core::{
    DecodeContext, Decoder, EncodeOptions, Encoder, Image, ImageBuffer, Limits, Object,
};
use primateria_format_png::{PngDecoder, PngEncoder};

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

/// 37×23 RGBA: gradients plus a small hash, so rows are neither flat nor repeated.
fn pattern(grey: bool, opaque: bool) -> Vec<u8> {
    let mut data = Vec::new();
    for y in 0..23u32 {
        for x in 0..37u32 {
            let red = (x * 6 + (x * 7919 + y * 104_729) % 13) as u8;
            let (green, blue) = if grey {
                (red, red)
            } else {
                ((y * 11) as u8, (x * y) as u8)
            };
            let alpha = if opaque { 255 } else { (x * 5 + y * 3) as u8 };
            data.extend_from_slice(&[red, green, blue, alpha]);
        }
    }
    data
}

#[test]
fn every_colour_type_round_trips_through_primateria_and_image() {
    for (grey, opaque, colour_type) in [
        (true, true, 0),
        (true, false, 4),
        (false, true, 2),
        (false, false, 6),
    ] {
        let data = pattern(grey, opaque);
        let buffer = ImageBuffer::rgba8(37, 23, data.clone()).unwrap();
        let png = PngEncoder
            .encode(
                &Object::Image(Image::new(buffer)),
                &EncodeOptions::default(),
            )
            .expect("encode");
        assert_eq!(png[25], colour_type);

        let oracle = image::load_from_memory(&png)
            .expect("oracle decode")
            .to_rgba8();
        assert_eq!(oracle.as_raw().as_slice(), data.as_slice());

        let ours = PngDecoder
            .decode(&png, &DecodeContext::new(&Limits::default()))
            .expect("our decoder");
        assert_eq!(ours.as_image().unwrap().buffer.data, data);
    }
}
