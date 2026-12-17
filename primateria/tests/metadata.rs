//! ICC, EXIF and DPI survive `Registry::convert` between PNG, JPEG, TIFF,
//! WebP and BMP, the way a phone photo (ICC, EXIF orientation, 72 dpi) is
//! converted.

#![cfg(all(
    feature = "png",
    feature = "jpeg",
    feature = "tiff",
    feature = "webp",
    feature = "bmp"
))]

use primateria::{registry, EncodeOptions, FormatId, Image, ImageBuffer, Limits, Object};

/// A stand-in RGB profile: only the header fields the encoders look at are real.
fn profile(len: usize) -> Vec<u8> {
    let mut profile: Vec<u8> = (0..len).map(|i| (i * 7) as u8).collect();
    profile[..4].copy_from_slice(&(len as u32).to_be_bytes());
    profile[16..20].copy_from_slice(b"RGB ");
    profile[36..40].copy_from_slice(b"acsp");
    profile
}

/// Little-endian EXIF with IFD0 holding Orientation = `value`.
fn exif(value: u8) -> Vec<u8> {
    let mut exif = b"II*\0\x08\0\0\0\x01\0".to_vec();
    exif.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, value, 0, 0, 0, 0, 0, 0, 0]);
    exif
}

/// A 4x2 photo-like JPEG carrying a 70 000-byte profile (two `APP2` chunks),
/// Orientation 6 and 72 dpi.
fn phone_jpeg() -> Vec<u8> {
    let rgba: Vec<u8> = (0..8u8)
        .flat_map(|i| [i * 30, 255 - i * 30, 128, 255])
        .collect();
    let mut image = Image::new(ImageBuffer::rgba8(4, 2, rgba).unwrap());
    image.meta.icc = Some(profile(70_000));
    image.meta.exif = Some(exif(6));
    image.meta.orientation = Some(6);
    image.meta.dpi = Some((72.0, 72.0));
    let registry = registry();
    let encoder = registry.encoder(FormatId::Jpeg).expect("jpeg encoder");
    encoder
        .encode(&Object::Image(image), &EncodeOptions::default())
        .unwrap()
}

fn decode(bytes: &[u8]) -> Image {
    let object = registry().decode(bytes, &Limits::default()).unwrap();
    object.as_image().unwrap().clone()
}

#[test]
fn jpeg_to_png_keeps_the_profile_exif_and_dpi() {
    let png = registry().convert(&phone_jpeg(), FormatId::Png).unwrap();
    let image = decode(&png);
    assert_eq!((image.buffer.width, image.buffer.height), (2, 4), "upright");
    let meta = image.meta;
    assert_eq!(meta.icc, Some(profile(70_000)));
    // `convert` turns the pixels upright, so the EXIF now says 1.
    assert_eq!(meta.exif, Some(exif(1)));
    assert_eq!(meta.orientation, Some(1));
    let (x, y) = meta.dpi.unwrap();
    assert!(
        (x - 72.0).abs() < 0.0127 && (y - 72.0).abs() < 0.0127,
        "{x} {y}"
    );
}

#[test]
fn png_to_jpeg_and_back_keeps_the_metadata() {
    let png = registry().convert(&phone_jpeg(), FormatId::Png).unwrap();
    let jpeg = registry().convert(&png, FormatId::Jpeg).unwrap();
    let meta = decode(&jpeg).meta;
    assert_eq!(meta.icc, Some(profile(70_000)));
    assert_eq!(meta.exif, Some(exif(1)));
    assert_eq!(meta.dpi, Some((72.0, 72.0)));
}

/// What each format carries: ICC, EXIF, and DPI within this many dpi.
const CARRIES: [(FormatId, bool, bool, Option<f32>); 6] = [
    (FormatId::Png, true, true, Some(0.0127)),
    (FormatId::Tiff, true, false, Some(0.005)),
    (FormatId::Webp, true, true, None),
    (FormatId::Bmp, false, false, Some(0.0127)),
    (FormatId::Psd, true, true, Some(0.001)),
    (FormatId::Pcx, false, false, Some(0.5)),
];

#[test]
fn each_format_keeps_what_it_can_hold() {
    let jpeg = phone_jpeg();
    for (format, icc, exif_kept, dpi) in CARRIES {
        let converted = registry().convert(&jpeg, format).unwrap();
        let meta = decode(&converted).meta;
        assert_eq!(meta.icc.is_some(), icc, "{format:?} icc");
        if icc {
            assert_eq!(meta.icc, Some(profile(70_000)), "{format:?}");
        }
        assert_eq!(meta.exif, exif_kept.then(|| exif(1)), "{format:?} exif");
        match (meta.dpi, dpi) {
            (Some((x, y)), Some(within)) => {
                assert!(
                    (x - 72.0).abs() < within && (y - 72.0).abs() < within,
                    "{format:?} {x} {y}"
                );
            }
            (None, None) => {}
            (got, want) => panic!("{format:?}: dpi {got:?}, expected within {want:?}"),
        }
    }
}

#[test]
fn png_dpi_survives_tiff() {
    let png = registry().convert(&phone_jpeg(), FormatId::Png).unwrap();
    let (px, py) = decode(&png).meta.dpi.unwrap();
    let tiff = registry().convert(&png, FormatId::Tiff).unwrap();
    let (tx, ty) = decode(&tiff).meta.dpi.unwrap();
    // TIFF stores hundredths of a dpi.
    assert!(
        (px - tx).abs() <= 0.005 && (py - ty).abs() <= 0.005,
        "{px} {tx}"
    );
}
