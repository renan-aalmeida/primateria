// Integration tests over the real fixtures; native only (no wasm-bindgen-test).
//
// The whole crate is gated on the features these tests exercise. With fewer
// features enabled the crate compiles empty, so `--no-default-features` stays
// warning-free.
#![cfg(all(feature = "png", feature = "webp", feature = "bmp", feature = "jpeg"))]

use std::path::PathBuf;

use midas_wasm::{convert_bytes, probe_bytes};

#[cfg(all(
    feature = "png",
    feature = "webp",
    feature = "jpeg",
    feature = "bmp",
    feature = "gif",
    feature = "tiff"
))]
use midas_wasm::formats;

const PNG_SIGNATURE: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const JPEG_SIGNATURE: &[u8] = &[0xFF, 0xD8, 0xFF];

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/fixtures")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

#[cfg(feature = "png")]
#[test]
fn webp_converts_to_png() {
    let out = convert_bytes(&fixture("lossless.webp"), "png").unwrap();
    assert!(out.starts_with(PNG_SIGNATURE));
}

#[cfg(feature = "png")]
#[test]
fn bmp_converts_to_png() {
    let out = convert_bytes(&fixture("bmp-rgb24.bmp"), "png").unwrap();
    assert!(out.starts_with(PNG_SIGNATURE));
}

#[cfg(feature = "jpeg")]
#[test]
fn probe_jpeg() {
    assert_eq!(probe_bytes(&fixture("baseline-420.jpg")), Some("jpeg"));
}

#[cfg(feature = "jpeg")]
#[test]
fn convert_target_is_case_insensitive() {
    let out = convert_bytes(&fixture("lossless.webp"), "JPG").unwrap();
    assert!(out.starts_with(JPEG_SIGNATURE));
}

#[cfg(all(
    feature = "png",
    feature = "webp",
    feature = "jpeg",
    feature = "bmp",
    feature = "gif",
    feature = "tiff"
))]
#[test]
fn formats_contains_all_default_formats() {
    let mut names = formats();
    names.sort();
    assert_eq!(names, ["bmp", "gif", "jpeg", "png", "tiff", "webp"]);
}
