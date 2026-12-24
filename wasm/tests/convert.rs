// Integration tests over the real fixtures; native only (no wasm-bindgen-test).
//
// The whole crate is gated on the features these tests exercise. With fewer
// features enabled the crate compiles empty, so `--no-default-features` stays
// warning-free.
#![cfg(all(feature = "png", feature = "webp", feature = "bmp", feature = "jpeg"))]

use std::path::PathBuf;

use primateria_wasm::{convert_bytes, error_code, format_names, probe_bytes, target_names};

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
    feature = "mka",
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
    let out = convert_bytes(&fixture("lossless.webp"), "png", None, None, None, false).unwrap();
    assert!(out.starts_with(PNG_SIGNATURE));
}

#[cfg(feature = "png")]
#[test]
fn bmp_converts_to_png() {
    let out = convert_bytes(&fixture("bmp-rgb24.bmp"), "png", None, None, None, false).unwrap();
    assert!(out.starts_with(PNG_SIGNATURE));
}

#[test]
fn from_forces_the_source_format() {
    let webp = fixture("lossless.webp");
    let out = convert_bytes(&webp, "png", None, None, Some("WEBP"), false).unwrap();
    assert!(out.starts_with(PNG_SIGNATURE));
    // Forced, not probed: the BMP decoder gets the WebP bytes and rejects them.
    assert!(convert_bytes(&webp, "png", None, None, Some("bmp"), false).is_err());
}

#[cfg(feature = "jpeg")]
#[test]
fn probe_jpeg() {
    assert_eq!(
        probe_bytes(&fixture("baseline-420.jpg"), None),
        Some("jpeg")
    );
}

#[cfg(feature = "jpeg")]
#[test]
fn convert_target_is_case_insensitive() {
    let out = convert_bytes(&fixture("lossless.webp"), "JPG", None, None, None, false).unwrap();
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
    feature = "mka",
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
    feature = "eml",
    feature = "ttf",
    feature = "woff",
    feature = "woff2"
))]
#[test]
fn formats_contains_all_default_formats() {
    let mut names = formats();
    names.retain(|name| !matches!(name.as_str(), "heic" | "avif"));
    names.sort();
    assert_eq!(
        names,
        [
            "aac", "adoc", "aiff", "ass", "au", "bmp", "bson", "cbor", "csv", "doc", "docx", "eml",
            "epub", "flac", "gif", "html", "icns", "ico", "ics", "ini", "ipynb", "jpeg", "json",
            "json5", "jsonl", "m4a", "markdown", "mka", "mobi", "mp3", "msgpack", "odp", "ods",
            "odt", "opus", "pcx", "pdf", "plist", "png", "pnm", "pptx", "psd", "qoi", "rtf", "srt",
            "svg", "text", "tga", "tiff", "toml", "tsv", "ttf", "vcf", "vorbis", "vtt", "wav",
            "webp", "woff", "woff2", "xls", "xlsx", "xml", "yaml"
        ]
    );
}

// The demo page has its own table of formats, with an icon for each, and does not offer one that is not there.
#[test]
fn the_demo_page_has_an_icon_for_every_format() {
    let table = include_str!("../../web/formats.js");
    for name in format_names() {
        assert!(
            table.contains(&format!("\n    {name}: '")),
            "{name} is not in web/formats.js"
        );
    }
}

#[cfg(feature = "jpeg")]
#[test]
fn quality_and_background_reach_the_jpeg_encoder() {
    let photo = fixture("photo-like.png");
    let default = convert_bytes(&photo, "jpeg", None, None, None, false).unwrap();
    let low = convert_bytes(&photo, "jpeg", Some(30.0), None, None, false).unwrap();
    assert!(
        low.len() < default.len(),
        "{} vs {}",
        low.len(),
        default.len()
    );

    // lossless.webp has 64 translucent pixels.
    let webp = fixture("lossless.webp");
    let white = convert_bytes(&webp, "jpeg", None, None, None, false).unwrap();
    let black = convert_bytes(&webp, "jpeg", None, Some("000000"), None, false).unwrap();
    assert_ne!(white, black);
}

#[cfg(all(feature = "json", feature = "yaml"))]
#[test]
fn hint_decides_between_text_formats_only() {
    // JSON is YAML too, and neither has a signature.
    assert_eq!(probe_bytes(b"{\"a\": 1}", None), Some("json"));
    assert_eq!(probe_bytes(b"{\"a\": 1}", Some("yml")), Some("yaml"));
    assert_eq!(probe_bytes(b"{\"a\": 1}", Some("nope")), Some("json"));
    // A PNG named .yml is still a PNG.
    assert_eq!(
        probe_bytes(&fixture("photo-like.png"), Some("yml")),
        Some("png")
    );
}

#[test]
fn tables_leaves_out_what_is_in_no_table() {
    let page = b"Text.\n\n| a |\n|---|\n| 1 |\n";
    let convert = |tables| convert_bytes(page, "csv", None, None, Some("md"), tables);
    assert_eq!(error_code(&convert(false).unwrap_err()), "would_lose_data");
    assert_eq!(convert(true).unwrap(), b"a\r\n1\r\n");
}

// `targets` repeats the rule of `Registry::convert_from`, so check every pair against it: an
// empty file fails to decode, but only after the class of the target was accepted.
#[test]
fn targets_are_the_formats_that_convert_accepts() {
    let names = format_names();
    let encodes = |to: &str| target_names(to).contains(&to);
    for from in &names {
        let targets = target_names(from);
        for to in &names {
            let refused = convert_bytes(b"", to, None, None, Some(from), false)
                .is_err_and(|err| error_code(&err) == "class_mismatch");
            assert_eq!(
                targets.contains(to),
                !refused && encodes(to),
                "{from} to {to}"
            );
        }
    }
    assert!(target_names("png").contains(&"webp"));
    assert!(!target_names("png").contains(&"svg"));
    assert!(target_names("nope").is_empty());
}
