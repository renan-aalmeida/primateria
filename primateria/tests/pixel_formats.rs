//! Every registered image encoder accepts every pixel format, and decoding its output
//! gives back the input converted with `ImageBuffer::to_format`.

use primateria::{
    DecodeContext, EncodeOptions, FormatId, Image, ImageBuffer, Limits, Object, PixelFormat,
};

const PIXEL_FORMATS: [PixelFormat; 4] = [
    PixelFormat::Rgba8,
    PixelFormat::Rgb8,
    PixelFormat::Gray8,
    PixelFormat::GrayAlpha8,
];

/// A smooth 8x8 gradient, opaque except one fully transparent pixel: GIF keeps
/// only on/off transparency and JPEG needs smooth content to stay close.
fn source(format: PixelFormat) -> ImageBuffer {
    let mut rgba = Vec::new();
    for y in 0..8u8 {
        for x in 0..8u8 {
            let alpha = if (x, y) == (7, 7) { 0 } else { 255 };
            rgba.extend_from_slice(&[x * 30, y * 30, 100 + x * 10, alpha]);
        }
    }
    ImageBuffer::rgba8(8, 8, rgba)
        .unwrap()
        .to_format(format)
        .unwrap()
        .into_owned()
}

#[test]
fn every_encoder_accepts_every_pixel_format() {
    let registry = primateria::registry();
    for id in registry.formats() {
        if id.class() != primateria::Class::Image {
            continue;
        }
        let Some(encoder) = registry.encoder(id) else {
            continue;
        };
        let decoder = registry.decoder(id).expect("a decoder for every encoder");
        for format in PIXEL_FORMATS {
            let input = source(format);
            let object = Object::Image(Image::new(input.clone()));
            let bytes = encoder
                .encode(&object, &EncodeOptions::default())
                .unwrap_or_else(|err| panic!("{id} rejects {format:?}: {err}"));
            let decoded = decoder
                .decode(&bytes, &DecodeContext::new(&Limits::default()))
                .unwrap_or_else(|err| panic!("{id} from {format:?} does not decode: {err}"));
            let decoded = &decoded.as_image().expect("image").buffer;
            assert_eq!((decoded.width, decoded.height), (8, 8), "{id} {format:?}");
            let mut expected = input.to_format(decoded.format).unwrap().into_owned().data;
            let channels = decoded.format.bytes_per_pixel();
            match id {
                FormatId::Jpeg => {
                    // Lossy and opaque: alpha comes back 255, colour stays close.
                    let mut total = 0u64;
                    for (ours, theirs) in expected
                        .chunks_exact(channels)
                        .zip(decoded.data.chunks_exact(channels))
                    {
                        assert_eq!(theirs[3], 255, "jpeg {format:?} alpha");
                        for channel in 0..3 {
                            total += u64::from(ours[channel].abs_diff(theirs[channel]));
                        }
                    }
                    let mean = total as f64 / (8.0 * 8.0 * 3.0);
                    assert!(mean <= 5.0, "jpeg {format:?}: mean abs error {mean}");
                }
                FormatId::Gif => {
                    // A transparent GIF pixel decodes as all zeros.
                    for pixel in expected.chunks_exact_mut(channels) {
                        if pixel[3] == 0 {
                            pixel.fill(0);
                        }
                    }
                    assert_eq!(decoded.data, expected, "gif {format:?}");
                }
                FormatId::Pcx => {
                    // Opaque: alpha is composited onto the white background.
                    let rgba = input.to_format(PixelFormat::Rgba8).unwrap();
                    let over = |c: u8, a: u8| {
                        ((u32::from(c) * u32::from(a) + 255 * (255 - u32::from(a)) + 127) / 255)
                            as u8
                    };
                    let composited: Vec<u8> = rgba
                        .data
                        .chunks_exact(4)
                        .flat_map(|p| [over(p[0], p[3]), over(p[1], p[3]), over(p[2], p[3])])
                        .collect();
                    let expected = ImageBuffer::new(8, 8, PixelFormat::Rgb8, composited).unwrap();
                    let expected = expected.to_format(decoded.format).unwrap();
                    assert_eq!(decoded.data, expected.data, "pcx {format:?}");
                }
                _ => assert_eq!(decoded.data, expected, "{id} {format:?}"),
            }
        }
    }
}
