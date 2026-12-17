//! ICC, EXIF and DPI through `PngEncoder` and `PngDecoder`, with the
//! `image` crate as the oracle for what was written.

use image::ImageDecoder;
use primateria_core::{
    DecodeContext, Decoder, EncodeOptions, Encoder, Image, ImageBuffer, Limits, Metadata, Object,
};
use primateria_format_png::{PngDecoder, PngEncoder};

/// A stand-in profile: only the header fields the encoder looks at are real.
fn profile(space: &[u8; 4], len: usize) -> Vec<u8> {
    let mut profile: Vec<u8> = (0..len).map(|i| (i * 7) as u8).collect();
    profile[..4].copy_from_slice(&(len as u32).to_be_bytes());
    profile[16..20].copy_from_slice(space);
    profile[36..40].copy_from_slice(b"acsp");
    profile
}

/// Little-endian EXIF with IFD0 holding Orientation = 6.
fn exif() -> Vec<u8> {
    let mut exif = b"II*\0\x08\0\0\0\x01\0".to_vec();
    exif.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
    exif
}

const COLOUR: [u8; 8] = [10, 20, 30, 255, 40, 50, 60, 255];
const GREY: [u8; 8] = [10, 10, 10, 255, 40, 40, 40, 255];

fn encode(rgba: &[u8], meta: &Metadata) -> Vec<u8> {
    let mut image = Image::new(ImageBuffer::rgba8(2, 1, rgba.to_vec()).unwrap());
    image.meta = meta.clone();
    PngEncoder
        .encode(&Object::Image(image), &EncodeOptions::default())
        .unwrap()
}

fn decoded_meta(png: &[u8]) -> Metadata {
    let object = PngDecoder
        .decode(png, &DecodeContext::new(&Limits::default()))
        .unwrap();
    object.as_image().unwrap().meta.clone()
}

fn chunk_names(png: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut pos = 8;
    while pos + 8 <= png.len() {
        let len = u32::from_be_bytes(png[pos..pos + 4].try_into().unwrap()) as usize;
        names.push(String::from_utf8_lossy(&png[pos + 4..pos + 8]).into_owned());
        pos += 12 + len;
    }
    names
}

fn colour_type(png: &[u8]) -> u8 {
    png[25]
}

fn full_meta(space: &[u8; 4]) -> Metadata {
    let mut meta = Metadata::default();
    meta.icc = Some(profile(space, 3000));
    meta.exif = Some(exif());
    meta.dpi = Some((300.0, 150.0));
    meta
}

#[test]
fn icc_exif_and_dpi_round_trip() {
    let meta = full_meta(b"RGB ");
    let png = encode(&COLOUR, &meta);
    assert_eq!(
        chunk_names(&png),
        ["IHDR", "iCCP", "pHYs", "eXIf", "IDAT", "IEND"]
    );

    let mut oracle = image::codecs::png::PngDecoder::new(std::io::Cursor::new(&png)).unwrap();
    assert_eq!(
        oracle.icc_profile().unwrap(),
        meta.icc,
        "image reads the iCCP"
    );
    assert_eq!(
        oracle.exif_metadata().unwrap(),
        meta.exif,
        "image reads the eXIf"
    );

    let decoded = decoded_meta(&png);
    assert_eq!(decoded.icc, meta.icc);
    assert_eq!(decoded.exif, meta.exif);
    assert_eq!(decoded.orientation, Some(6));
    // pHYs holds whole pixels per metre: within half of one, 0.0127 dpi.
    let (x, y) = decoded.dpi.unwrap();
    assert!(
        (x - 300.0).abs() < 0.0127 && (y - 150.0).abs() < 0.0127,
        "{x} {y}"
    );
    assert!(
        encode(&COLOUR, &decoded) == png,
        "decoded metadata writes the same bytes"
    );
}

#[test]
fn no_metadata_writes_no_chunks() {
    let png = encode(&COLOUR, &Metadata::default());
    assert_eq!(chunk_names(&png), ["IHDR", "IDAT", "IEND"]);
    assert_eq!(decoded_meta(&png), Metadata::default());
}

#[test]
fn the_profile_follows_the_colour_type() {
    // An RGB profile keeps grey pixels in colour type 2.
    let png = encode(&GREY, &full_meta(b"RGB "));
    assert_eq!(
        (colour_type(&png), decoded_meta(&png).icc.is_some()),
        (2, true)
    );
    // A grey profile on grey pixels stays grey.
    let png = encode(&GREY, &full_meta(b"GRAY"));
    assert_eq!(
        (colour_type(&png), decoded_meta(&png).icc.is_some()),
        (0, true)
    );
    // A grey profile cannot describe colour pixels, nor CMYK any PNG.
    for (pixels, space) in [(COLOUR, b"GRAY"), (COLOUR, b"CMYK"), (GREY, b"CMYK")] {
        let png = encode(&pixels, &full_meta(space));
        assert!(!chunk_names(&png).contains(&"iCCP".to_string()));
        assert_eq!(decoded_meta(&png).exif, Some(exif()), "the rest is kept");
    }
}

#[test]
fn ffmpeg_aspect_only_phys_invents_no_dpi() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/photo-like.png"
    );
    let png = std::fs::read(path).unwrap();
    assert!(chunk_names(&png).contains(&"pHYs".to_string()));
    assert_eq!(decoded_meta(&png), Metadata::default());
}
