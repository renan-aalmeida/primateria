//! ICC, EXIF and DPI through `JpegEncoder` and `JpegDecoder`, with the
//! `image` crate as the oracle for what was written.

use image::ImageDecoder;
use primateria_core::{
    DecodeContext, Decoder, EncodeOptions, Encoder, Image, ImageBuffer, Limits, Metadata, Object,
};
use primateria_format_jpeg::{JpegDecoder, JpegEncoder};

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

fn full_meta(space: &[u8; 4], icc_len: usize) -> Metadata {
    let mut meta = Metadata::default();
    meta.icc = Some(profile(space, icc_len));
    meta.exif = Some(exif());
    meta.dpi = Some((300.0, 150.0));
    meta
}

fn encode(meta: &Metadata) -> Vec<u8> {
    let rgba = [10, 20, 30, 255].repeat(16 * 8);
    let mut image = Image::new(ImageBuffer::rgba8(16, 8, rgba).unwrap());
    image.meta = meta.clone();
    JpegEncoder
        .encode(&Object::Image(image), &EncodeOptions::default())
        .unwrap()
}

fn decoded_meta(jpeg: &[u8]) -> Metadata {
    let object = JpegDecoder
        .decode(jpeg, &DecodeContext::new(&Limits::default()))
        .unwrap();
    object.as_image().unwrap().meta.clone()
}

/// (offset, end) of each marker segment before `SOS`.
fn segments(jpeg: &[u8]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut pos = 2;
    while jpeg[pos + 1] != 0xDA {
        let end = pos + 2 + usize::from(u16::from_be_bytes([jpeg[pos + 2], jpeg[pos + 3]]));
        found.push((pos, end));
        pos = end;
    }
    found
}

fn markers(jpeg: &[u8]) -> Vec<u8> {
    segments(jpeg).iter().map(|&(at, _)| jpeg[at + 1]).collect()
}

#[test]
fn icc_exif_and_dpi_round_trip() {
    // 150 000 bytes take three APP2 chunks.
    let meta = full_meta(b"RGB ", 150_000);
    let jpeg = encode(&meta);
    assert_eq!(markers(&jpeg)[..5], [0xE0, 0xE1, 0xE2, 0xE2, 0xE2]);

    let mut oracle = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(&jpeg)).unwrap();
    assert_eq!(
        oracle.icc_profile().unwrap(),
        meta.icc,
        "image joins the APP2 chunks"
    );
    assert_eq!(
        oracle.exif_metadata().unwrap(),
        meta.exif,
        "image reads the APP1"
    );

    let decoded = decoded_meta(&jpeg);
    assert_eq!(decoded.icc, meta.icc);
    assert_eq!(decoded.exif, meta.exif);
    assert_eq!(decoded.dpi, meta.dpi);
    assert_eq!(decoded.orientation, Some(6));
    assert!(
        encode(&decoded) == jpeg,
        "decoded metadata writes the same bytes"
    );
}

#[test]
fn no_metadata_writes_only_jfif_without_dpi() {
    let jpeg = encode(&Metadata::default());
    assert!(!markers(&jpeg)
        .iter()
        .any(|marker| matches!(marker, 0xE1 | 0xE2)));
    assert_eq!(decoded_meta(&jpeg), Metadata::default());
}

#[test]
fn icc_chunks_join_in_number_order_and_a_gap_drops_the_profile() {
    let meta = full_meta(b"RGB ", 150_000);
    let jpeg = encode(&meta);
    let app2: Vec<_> = segments(&jpeg)
        .into_iter()
        .filter(|&(at, _)| jpeg[at + 1] == 0xE2)
        .collect();
    let (start, end) = (app2[0].0, app2[2].1);
    let piece = |index: usize| &jpeg[app2[index].0..app2[index].1];

    let reordered = [&jpeg[..start], piece(2), piece(0), piece(1), &jpeg[end..]].concat();
    assert_eq!(decoded_meta(&reordered).icc, meta.icc);

    let gap = [&jpeg[..start], piece(0), piece(2), &jpeg[end..]].concat();
    let decoded = decoded_meta(&gap);
    assert_eq!(decoded.icc, None, "chunk 2 of 3 missing");
    assert_eq!(decoded.exif, meta.exif, "the rest is kept");
}

#[test]
fn jfif_dots_per_cm_read_as_dpi() {
    let mut jpeg = encode(&full_meta(b"RGB ", 200));
    // SOI, APP0 marker and length, "JFIF\0", version: units at 13, densities after.
    jpeg[13..18].copy_from_slice(&[2, 0, 118, 0, 59]);
    let (x, y) = decoded_meta(&jpeg).dpi.unwrap();
    assert!(
        (x - 299.72).abs() < 0.001 && (y - 149.86).abs() < 0.001,
        "{x} {y}"
    );
    jpeg[13] = 0;
    assert_eq!(decoded_meta(&jpeg).dpi, None, "units 0 is an aspect ratio");
}

#[test]
fn what_a_jpeg_cannot_hold_is_not_written() {
    // A grey or CMYK profile cannot describe the YCbCr frame.
    for space in [b"GRAY", b"CMYK"] {
        let jpeg = encode(&full_meta(space, 200));
        assert!(!markers(&jpeg).contains(&0xE2), "{space:?}");
        assert_eq!(decoded_meta(&jpeg).exif, Some(exif()));
    }
    // EXIF over one APP1 segment.
    let mut meta = Metadata::default();
    meta.exif = Some([exif(), vec![0; 65528 - exif().len()]].concat());
    assert!(!markers(&encode(&meta)).contains(&0xE1));
    meta.exif = Some([exif(), vec![0; 65527 - exif().len()]].concat());
    assert_eq!(
        decoded_meta(&encode(&meta)).exif,
        meta.exif,
        "65527 bytes fit"
    );
}
