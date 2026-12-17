//! BMP `BI_JPEG` / `BI_PNG`: the BMP decoder reaches the JPEG and PNG
//! decoders through `DecodeContext::decode_nested`, never through a crate
//! dependency.
#![cfg(all(feature = "bmp", feature = "png", feature = "jpeg"))]

use primateria::{DecodeContext, Error, FormatId, Limits, Object};

const BI_JPEG: u32 = 4;
const BI_PNG: u32 = 5;

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

/// A 40-byte `BITMAPINFOHEADER` BMP whose pixel data is `payload`.
fn wrap(compression: u32, width: u32, height: u32, payload: &[u8]) -> Vec<u8> {
    let offset = 14 + 40;
    let mut bmp = Vec::new();
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&((offset + payload.len()) as u32).to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&(offset as u32).to_le_bytes());
    bmp.extend_from_slice(&40u32.to_le_bytes());
    bmp.extend_from_slice(&(width as i32).to_le_bytes());
    bmp.extend_from_slice(&(height as i32).to_le_bytes());
    bmp.extend_from_slice(&1u16.to_le_bytes()); // planes
    bmp.extend_from_slice(&0u16.to_le_bytes()); // bit count: the payload's own
    bmp.extend_from_slice(&compression.to_le_bytes());
    bmp.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    bmp.extend_from_slice(&[0; 16]); // resolution, colours used, colours important
    bmp.extend_from_slice(payload);
    bmp
}

fn decode(bytes: &[u8]) -> primateria::Result<Object> {
    primateria::registry().decode(bytes, &Limits::default())
}

/// The fixture, its decoded image, and a BMP wrapping it at the same size.
fn wrapped(compression: u32, name: &str) -> (Object<'static>, Vec<u8>) {
    let payload = fixture(name);
    let direct = decode(&payload).expect("payload decodes").into_owned();
    let buffer = &direct.as_image().expect("image").buffer;
    let bmp = wrap(compression, buffer.width, buffer.height, &payload);
    (direct, bmp)
}

#[test]
fn bmp_wrapping_png_decodes_like_the_png() {
    let (direct, bmp) = wrapped(BI_PNG, "png-rgba8.png");
    assert_eq!(primateria::registry().probe(&bmp), Some(FormatId::Bmp));
    assert_eq!(decode(&bmp).expect("bmp decodes"), direct);
}

#[test]
fn bmp_wrapping_jpeg_decodes_like_the_jpeg() {
    let (direct, bmp) = wrapped(BI_JPEG, "baseline-444.jpg");
    assert_eq!(primateria::registry().probe(&bmp), Some(FormatId::Bmp));
    assert_eq!(decode(&bmp).expect("bmp decodes"), direct);
}

#[test]
fn embedded_payload_without_a_registry_is_unsupported() {
    let registry = primateria::registry();
    let bmp_decoder = registry.decoder(FormatId::Bmp).expect("bmp decoder");
    for (compression, name) in [(BI_PNG, "png-rgba8.png"), (BI_JPEG, "baseline-444.jpg")] {
        let (_, bmp) = wrapped(compression, name);
        let err = bmp_decoder
            .decode(&bmp, &DecodeContext::new(&Limits::default()))
            .unwrap_err();
        assert!(
            matches!(err, Error::UnsupportedFeature("nested image")),
            "{name}: {err:?}"
        );
    }
}

#[test]
fn embedded_image_size_must_match_the_header() {
    let payload = fixture("png-rgba8.png");
    let direct = decode(&payload).expect("payload decodes");
    let buffer = &direct.as_image().expect("image").buffer;
    for (width, height) in [
        (buffer.width + 1, buffer.height),
        (buffer.width, buffer.height + 1),
    ] {
        let err = decode(&wrap(BI_PNG, width, height, &payload)).unwrap_err();
        assert!(
            matches!(err, Error::Corrupt("bmp: embedded image size mismatch")),
            "{width}x{height}: {err:?}"
        );
    }
}
