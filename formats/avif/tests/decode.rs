//! AVIF files against ffmpeg's pixels for the same pictures (see
//! `fixtures.sh`), and files that are damaged or not supported.

use primateria_core::{
    apply_orientation, exif, Confidence, DecodeContext, Decoder, Error, Image, Limits, Object,
    PixelFormat, Probe, Result,
};
use primateria_format_avif::{AvifDecoder, AvifProbe};

const FILES: [(&str, u32, u32, PixelFormat, u8); 13] = [
    ("avif-single", 70, 50, PixelFormat::Rgb8, 1),
    ("avif-animated", 70, 50, PixelFormat::Rgb8, 1),
    ("avif-corner", 70, 50, PixelFormat::Rgb8, 1),
    ("avif-grid", 149, 99, PixelFormat::Rgb8, 6),
    ("avif-long-boxes", 149, 99, PixelFormat::Rgb8, 6),
    ("avif-gray", 70, 50, PixelFormat::Gray8, 2),
    ("avif-alpha", 70, 50, PixelFormat::Rgba8, 1),
    ("avif-gray-alpha", 70, 50, PixelFormat::GrayAlpha8, 1),
    ("avif-10-bit", 70, 50, PixelFormat::Rgb8, 1),
    ("avif-422-12-bit", 70, 50, PixelFormat::Rgb8, 1),
    ("avif-444", 70, 50, PixelFormat::Rgb8, 1),
    ("avif-rgb", 70, 50, PixelFormat::Rgb8, 1),
    ("avif-cropped", 40, 30, PixelFormat::Rgb8, 7),
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn decode(bytes: &[u8], limits: &Limits) -> Result<Image> {
    match AvifDecoder.decode(bytes, &DecodeContext::new(limits))? {
        Object::Image(image) => Ok(image),
        _ => unreachable!(),
    }
}

#[test]
fn every_file_has_the_pixels_of_ffmpeg() {
    for (name, width, height, format, orientation) in FILES {
        let bytes = fixture(&format!("{name}.avif"));
        assert_eq!(AvifProbe.probe(&bytes), Confidence::Certain, "{name}");
        let image = decode(&bytes, &Limits::default()).unwrap();
        let buffer = &image.buffer;
        assert_eq!((buffer.width, buffer.height), (width, height), "{name}");
        assert_eq!(buffer.format, format, "{name}");
        assert_eq!(image.meta.orientation, Some(orientation), "{name}");
        let expected = fixture(&format!("{name}.raw"));
        // The only .raw that is not in the format of the image.
        let expected_format = match format {
            PixelFormat::GrayAlpha8 => PixelFormat::Rgba8,
            _ => format,
        };
        let pixels = buffer.to_format(expected_format).unwrap();
        assert_eq!(pixels.data.len(), expected.len(), "{name}");
        let differs = pixels.data.iter().zip(&expected).position(|(a, b)| a != b);
        assert_eq!(differs, None, "{name}");
    }
}

/// The same picture, but its colours are said to be multiplied with alpha.
#[test]
fn premultiplied_colours_are_divided_by_alpha() {
    let read = |name| {
        decode(&fixture(name), &Limits::default())
            .unwrap()
            .buffer
            .data
    };
    let (divided, stored) = (read("avif-premultiplied.avif"), read("avif-alpha.avif"));
    for (divided, stored) in divided.chunks_exact(4).zip(stored.chunks_exact(4)) {
        let alpha = f32::from(stored[3]);
        assert_eq!(divided[3], stored[3]);
        for (divided, stored) in divided[..3].iter().zip(stored) {
            let expected = (f32::from(*stored) * 255.0 / alpha.max(1.0)).min(255.0);
            assert!(
                (f32::from(*divided) - expected).abs() <= 0.5,
                "{stored} by {alpha}"
            );
        }
    }
}

#[test]
fn a_photo_keeps_its_profile_and_exif_and_is_turned_once() {
    let image = decode(&fixture("avif-grid.avif"), &Limits::default()).unwrap();
    assert_eq!(image.meta.icc_colour_space(), Some(*b"RGB "));
    let blob = image.meta.exif.as_deref().unwrap();
    assert_eq!(&blob[..4], b"MM\0*");
    assert_eq!(exif::orientation(blob), Some(6));
    let upright = apply_orientation(image).unwrap();
    assert_eq!((upright.buffer.width, upright.buffer.height), (99, 149));
    assert_eq!(exif::orientation(&upright.meta.exif.unwrap()), Some(1));
}

#[test]
fn what_would_look_wrong_is_refused() {
    for name in ["overlay", "hdr", "property", "layers"] {
        let result = decode(
            &fixture(&format!("unsupported-{name}.avif")),
            &Limits::default(),
        );
        let is_refused = matches!(result, Err(Error::UnsupportedFeature(_)));
        assert!(is_refused, "{name}: {result:?}");
    }
}

#[test]
fn limits_hold_before_anything_is_decoded() {
    for (name, max_dimension) in [("avif-grid", 148), ("avif-single", 69)] {
        let limits = Limits {
            max_dimension,
            ..Limits::default()
        };
        let result = decode(&fixture(&format!("{name}.avif")), &limits);
        assert!(matches!(result, Err(Error::LimitExceeded(_))), "{result:?}");
    }
}

#[test]
fn damaged_files_end_in_an_error_or_an_image() {
    let limits = Limits::default();
    for (name, ..) in FILES {
        let bytes = fixture(&format!("{name}.avif"));
        let whole = decode(&bytes, &limits).unwrap();
        for len in (0..bytes.len()).step_by(97) {
            // The image is there if only what comes after it is cut off.
            if let Ok(image) = decode(&bytes[..len], &limits) {
                assert!(image.buffer == whole.buffer, "{name} cut to {len}");
            }
        }
        let mut damaged = bytes.clone();
        for (at, change) in (0..bytes.len())
            .step_by(61)
            .zip([1, 0x80, 0xff].iter().cycle())
        {
            damaged[at] ^= change;
            let _ = decode(&damaged, &limits);
            damaged[at] ^= change;
        }
    }
}
