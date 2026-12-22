//! The fixtures are icons whose pixels `pixel` gives, compressed by a script;
//! Pillow reads the same pixels from `icns-rgb.icns` and `icns-plain.icns`.
//! Pillow also reads the files the encoder writes.

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, FormatId, Image,
    ImageBuffer, Limits, Object, PixelFormat, Probe, Registry, Result,
};
use primateria_format_icns::{IcnsDecoder, IcnsEncoder, IcnsProbe};

const RGB: &[u8] = include_bytes!("fixtures/icns-rgb.icns");
const ARGB: &[u8] = include_bytes!("fixtures/icns-argb.icns");
const PLAIN: &[u8] = include_bytes!("fixtures/icns-plain.icns");

fn decode(input: &[u8]) -> Result<ImageBuffer> {
    let mut registry = Registry::new();
    registry
        .register_probe(FormatId::Icns, Box::new(IcnsProbe))
        .register_decoder(FormatId::Icns, Box::new(IcnsDecoder))
        .register_decoder(FormatId::Png, Box::new(primateria_format_png::PngDecoder));
    let object = registry.decode(input, &Limits::default())?;
    Ok(object.as_image().expect("image").buffer.clone())
}

fn pixel(x: u32, y: u32, size: u32) -> [u8; 4] {
    let blue = if (x / 4 + y / 4) % 2 == 1 { 200 } else { 40 };
    let alpha = match size {
        128 if x > 9 => 255,
        128 => 0,
        _ => (x + y) * 9,
    };
    [x * 255 / (size - 1), y * 255 / (size - 1), blue, alpha].map(|v| v.min(255) as u8)
}

fn expected(size: u32, opaque: bool) -> Vec<u8> {
    let at = |n| pixel(n % size, n / size, size);
    let all = (0..size * size).map(at);
    all.flat_map(|[r, g, b, a]| [r, g, b, if opaque { 255 } else { a }])
        .collect()
}

#[test]
fn the_largest_icon_is_read() {
    for (file, size, opaque) in [(RGB, 128, false), (ARGB, 32, false), (PLAIN, 16, true)] {
        assert_eq!(IcnsProbe.probe(file), Confidence::Certain);
        let image = decode(file).unwrap();
        assert_eq!(
            (image.width, image.height, image.format),
            (size, size, PixelFormat::Rgba8)
        );
        assert!(image.data == expected(size, opaque), "{size}");
    }
}

#[test]
fn what_is_written_reads_back() {
    let encode = |width, height| {
        let data = (0..width * height * 4).map(|n| (n % 251) as u8).collect();
        let image = ImageBuffer::rgba8(width, height, data).unwrap();
        let object = Object::Image(Image::new(image.clone()));
        let file = IcnsEncoder.encode(&object, &EncodeOptions::default());
        (image, file)
    };
    for size in [16, 32, 64, 128, 256, 512, 1024] {
        let (image, file) = encode(size, size);
        let file = file.unwrap();
        assert_eq!(file[4..8], (file.len() as u32).to_be_bytes());
        assert_eq!(decode(&file).unwrap(), image);
    }
    for (width, height) in [(16, 32), (48, 48), (100, 100), (2048, 2048)] {
        let (_, file) = encode(width, height);
        assert!(
            matches!(file, Err(Error::UnsupportedFeature(_))),
            "{width}x{height}"
        );
    }
}

#[test]
fn what_cannot_be_read() {
    let file = |entries: &[(&[u8; 4], &[u8])]| {
        let mut out = b"icns\0\0\0\0".to_vec();
        for (kind, data) in entries {
            out.extend_from_slice(*kind);
            out.extend_from_slice(&(data.len() as u32 + 8).to_be_bytes());
            out.extend_from_slice(data);
        }
        let len = out.len() as u32;
        out[4..8].copy_from_slice(&len.to_be_bytes());
        out
    };
    let jpeg2000: &[u8] = b"\0\0\0\x0cjP  \r\n\x87\n";
    assert!(matches!(
        decode(&file(&[(b"ic09", jpeg2000)])),
        Err(Error::UnsupportedFeature(_))
    ));
    // A smaller icon that can be read is better than none.
    let small = file(&[(b"ic09", jpeg2000), (b"is32", &[255; 6 * 4])]);
    assert_eq!(decode(&small).unwrap().width, 16);
    assert!(matches!(decode(&file(&[])), Err(Error::Corrupt(_))));
    assert!(matches!(
        decode(&file(&[(b"is32", &[255; 5])])),
        Err(Error::Corrupt(_))
    ));
    for len in 0..RGB.len() {
        let error = IcnsDecoder.decode(&RGB[..len], &DecodeContext::new(&Limits::default()));
        assert!(matches!(error, Err(Error::Corrupt(_))), "{len}");
    }
}
