//! Hostile and out-of-scope input must produce errors, never panics.

use primateria_core::{DecodeContext, Decoder, Error, Limits};
use primateria_format_webp::WebpDecoder;

fn riff(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (fourcc, data) in chunks {
        body.extend_from_slice(*fourcc);
        body.extend_from_slice(&(data.len() as u32).to_le_bytes());
        body.extend_from_slice(data);
        if data.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(&body);
    out
}

fn lossless_fixture() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/lossless.webp"
    ))
    .expect("read fixture")
}

#[test]
fn garbage_lossy_vp8_is_corrupt() {
    let bytes = riff(&[(b"VP8 ", b"not really a lossy stream")]);
    let err = WebpDecoder
        .decode(&bytes, &DecodeContext::new(&Limits::default()))
        .unwrap_err();
    assert!(matches!(
        err,
        Error::Corrupt("webp: lossy VP8 bad start code")
    ));
}

#[test]
fn vp8x_without_an_image_is_corrupt() {
    let bytes = riff(&[(b"VP8X", &[0u8; 10])]);
    let err = WebpDecoder
        .decode(&bytes, &DecodeContext::new(&Limits::default()))
        .unwrap_err();
    assert!(matches!(err, Error::Corrupt("webp: missing image chunk")));
}

#[test]
fn bad_signature_is_corrupt() {
    let bytes = riff(&[(b"VP8L", &[0u8; 5])]);
    let err = WebpDecoder
        .decode(&bytes, &DecodeContext::new(&Limits::default()))
        .unwrap_err();
    assert!(matches!(err, Error::Corrupt("webp: bad vp8l signature")));
}

#[test]
fn nonzero_version_is_corrupt() {
    let bytes = riff(&[(b"VP8L", &[0x2f, 0, 0, 0, 0x20])]);
    let err = WebpDecoder
        .decode(&bytes, &DecodeContext::new(&Limits::default()))
        .unwrap_err();
    assert!(matches!(
        err,
        Error::Corrupt("webp: unsupported vp8l version")
    ));
}

#[test]
fn oversized_dimensions_hit_pixel_limit() {
    let bytes = riff(&[(b"VP8L", &[0x2f, 0xFF, 0xFF, 0xFF, 0x0F])]);
    let err = WebpDecoder
        .decode(&bytes, &DecodeContext::new(&Limits::default()))
        .unwrap_err();
    assert!(matches!(err, Error::LimitExceeded("pixels")));
}

#[test]
fn input_byte_limit_is_enforced() {
    let bytes = lossless_fixture();
    let limits = Limits {
        max_input_bytes: 8,
        ..Limits::default()
    };
    let err = WebpDecoder
        .decode(&bytes, &DecodeContext::new(&limits))
        .unwrap_err();
    assert!(matches!(err, Error::LimitExceeded("input bytes")));
}

#[test]
fn truncated_stream_is_an_error_not_a_panic() {
    let bytes = lossless_fixture();
    let cuts = [0, 4, 12, 20, 32, bytes.len() / 2];
    for cut in cuts {
        let result = WebpDecoder.decode(&bytes[..cut], &DecodeContext::new(&Limits::default()));
        assert!(
            result.is_err(),
            "prefix of {cut} bytes should not decode successfully"
        );
    }
}
