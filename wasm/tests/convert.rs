// Integration tests over the real fixtures; native only (no wasm-bindgen-test).
//
// The whole crate is gated on the features these tests exercise. With fewer
// features enabled the crate compiles empty, so `--no-default-features` stays
// warning-free.
#![cfg(all(feature = "png", feature = "webp", feature = "bmp", feature = "jpeg"))]

use std::path::PathBuf;

use primateria_wasm::{convert_bytes, probe_bytes};

#[cfg(all(
    feature = "png",
    feature = "webp",
    feature = "jpeg",
    feature = "bmp",
    feature = "gif",
    feature = "tiff",
    feature = "ico",
    feature = "icns",
    feature = "pnm",
    feature = "qoi",
    feature = "tga",
    feature = "pcx",
    feature = "psd",
    feature = "svg",
    feature = "wav",
    feature = "aiff",
    feature = "flac",
    feature = "mp3",
    feature = "vorbis",
    feature = "au",
    feature = "m4a",
    feature = "aac",
    feature = "opus",
    feature = "json",
    feature = "yaml",
    feature = "toml",
    feature = "ini",
    feature = "srt",
    feature = "vtt",
    feature = "ass",
    feature = "vcf",
    feature = "ics",
    feature = "csv",
    feature = "tsv",
    feature = "xml",
    feature = "jsonl",
    feature = "json5",
    feature = "msgpack",
    feature = "cbor",
    feature = "bson",
    feature = "plist",
    feature = "xlsx",
    feature = "ods"
))]
use primateria_wasm::formats;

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
    let out = convert_bytes(&fixture("lossless.webp"), "png", None, None, None).unwrap();
    assert!(out.starts_with(PNG_SIGNATURE));
}

#[cfg(feature = "png")]
#[test]
fn bmp_converts_to_png() {
    let out = convert_bytes(&fixture("bmp-rgb24.bmp"), "png", None, None, None).unwrap();
    assert!(out.starts_with(PNG_SIGNATURE));
}

#[test]
fn from_forces_the_source_format() {
    let webp = fixture("lossless.webp");
    let out = convert_bytes(&webp, "png", None, None, Some("WEBP")).unwrap();
    assert!(out.starts_with(PNG_SIGNATURE));
    // Forced, not probed: the BMP decoder gets the WebP bytes and rejects them.
    assert!(convert_bytes(&webp, "png", None, None, Some("bmp")).is_err());
}

#[cfg(feature = "jpeg")]
#[test]
fn probe_jpeg() {
    assert_eq!(probe_bytes(&fixture("baseline-420.jpg")), Some("jpeg"));
}

#[cfg(feature = "jpeg")]
#[test]
fn convert_target_is_case_insensitive() {
    let out = convert_bytes(&fixture("lossless.webp"), "JPG", None, None, None).unwrap();
    assert!(out.starts_with(JPEG_SIGNATURE));
}

#[cfg(all(
    feature = "png",
    feature = "webp",
    feature = "jpeg",
    feature = "bmp",
    feature = "gif",
    feature = "tiff",
    feature = "ico",
    feature = "icns",
    feature = "pnm",
    feature = "qoi",
    feature = "tga",
    feature = "pcx",
    feature = "psd",
    feature = "svg",
    feature = "wav",
    feature = "aiff",
    feature = "flac",
    feature = "mp3",
    feature = "vorbis",
    feature = "au",
    feature = "m4a",
    feature = "aac",
    feature = "opus",
    feature = "json",
    feature = "yaml",
    feature = "toml",
    feature = "ini",
    feature = "srt",
    feature = "vtt",
    feature = "ass",
    feature = "vcf",
    feature = "ics",
    feature = "csv",
    feature = "tsv",
    feature = "xml",
    feature = "jsonl",
    feature = "json5",
    feature = "msgpack",
    feature = "cbor",
    feature = "bson",
    feature = "plist",
    feature = "xlsx",
    feature = "ods",
    feature = "xls",
    feature = "markdown",
    feature = "html",
    feature = "text",
    feature = "adoc",
    feature = "docx",
    feature = "odt",
    feature = "rtf",
    feature = "doc",
    feature = "pptx",
    feature = "odp",
    feature = "epub",
    feature = "mobi",
    feature = "pdf",
    feature = "ipynb",
    feature = "eml"
))]
#[test]
fn formats_contains_all_default_formats() {
    let mut names = formats();
    names.retain(|name| *name != "heic");
    names.sort();
    assert_eq!(
        names,
        [
            "aac", "adoc", "aiff", "ass", "au", "bmp", "bson", "cbor", "csv", "doc", "docx", "eml",
            "epub", "flac", "gif", "html", "icns", "ico", "ics", "ini", "ipynb", "jpeg", "json",
            "json5", "jsonl", "m4a", "markdown", "mobi", "mp3", "msgpack", "odp", "ods", "odt",
            "opus", "pcx", "pdf", "plist", "png", "pnm", "pptx", "psd", "qoi", "rtf", "srt", "svg",
            "text", "tga", "tiff", "toml", "tsv", "vcf", "vorbis", "vtt", "wav", "webp", "xls",
            "xlsx", "xml", "yaml"
        ]
    );
}

#[cfg(feature = "jpeg")]
#[test]
fn quality_and_background_reach_the_jpeg_encoder() {
    let photo = fixture("photo-like.png");
    let default = convert_bytes(&photo, "jpeg", None, None, None).unwrap();
    let low = convert_bytes(&photo, "jpeg", Some(30.0), None, None).unwrap();
    assert!(
        low.len() < default.len(),
        "{} vs {}",
        low.len(),
        default.len()
    );

    // lossless.webp has 64 translucent pixels.
    let webp = fixture("lossless.webp");
    let white = convert_bytes(&webp, "jpeg", None, None, None).unwrap();
    let black = convert_bytes(&webp, "jpeg", None, Some("000000"), None).unwrap();
    assert_ne!(white, black);
}
