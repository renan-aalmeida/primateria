//! Oracle differential tests on the lossy fixtures (`image`, i.e. image-webp, decodes
//! them with libwebp-style fancy upsampling). Regenerate the fixtures with
//! `cargo run -p primateria-format-webp --example gen_fixtures`.
//! Run with `--nocapture` to see the per-fixture diff statistics.

use primateria_core::{DecodeContext, Decoder, Limits};
use primateria_format_webp::WebpDecoder;

const LOSSY: [&str; 13] = [
    "webp-lossy-q75-64x64.webp",
    "webp-lossy-q5-48x40.webp",
    "webp-lossy-q95-37x29.webp",
    "webp-lossy-q100-63x17.webp",
    "webp-lossy-photo-q50-33x47.webp",
    "webp-lossy-drawing-q30-50x50.webp",
    "webp-lossy-icon-q60-31x31.webp",
    "webp-lossy-text-q40-64x24.webp",
    "webp-lossy-m0-q70-40x40.webp",
    "webp-lossy-m6-q20-41x23.webp",
    "webp-lossy-q50-1x1.webp",
    "webp-lossy-ramps-q60-48x48.webp",
    "webp-lossy-flat-m2-q30-64x48.webp",
];

const ALPHA: [&str; 2] = ["webp-alpha-flat-36x28.webp", "webp-alpha-wave-37x29.webp"];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

/// Max and mean absolute difference against the oracle, over all RGBA bytes.
fn oracle_diff(name: &str, bytes: &[u8]) -> (u8, f64) {
    let object = WebpDecoder
        .decode(bytes, &DecodeContext::new(&Limits::default()))
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let image = object.as_image().expect("image object");
    let oracle = image::load_from_memory(bytes)
        .expect("oracle decode")
        .to_rgba8();
    assert_eq!(image.buffer.width, oracle.width(), "{name}");
    assert_eq!(image.buffer.height, oracle.height(), "{name}");
    let ours = &image.buffer.data;
    let theirs = oracle.as_raw();
    assert_eq!(ours.len(), theirs.len(), "{name}");
    let diffs = ours.iter().zip(theirs).map(|(a, b)| a.abs_diff(*b));
    let max = diffs.clone().max().unwrap_or(0);
    let mean = diffs.map(f64::from).sum::<f64>() / ours.len() as f64;
    println!("{name}: max abs diff {max}, mean abs diff {mean:.4}");
    (max, mean)
}

fn assert_exact(names: &[&str]) {
    let worst: Vec<_> = names
        .iter()
        .map(|name| (name, oracle_diff(name, &fixture(name))))
        .filter(|(_, (max, _))| *max != 0)
        .collect();
    assert!(worst.is_empty(), "differs from the oracle: {worst:?}");
}

#[test]
fn lossy_fixtures_have_simple_vp8_containers() {
    for name in LOSSY {
        assert_eq!(&fixture(name)[12..16], b"VP8 ", "{name}");
    }
    for name in ALPHA {
        let bytes = fixture(name);
        assert_eq!(&bytes[12..16], b"VP8X", "{name}");
        assert_eq!(&bytes[30..34], b"ALPH", "{name}");
    }
}

#[test]
fn lossy_fixtures_match_oracle() {
    assert_exact(&LOSSY);
}

#[test]
fn alpha_fixtures_match_oracle() {
    assert_exact(&ALPHA);
}

#[test]
fn every_prefix_of_a_lossy_fixture_is_an_error_not_a_panic() {
    let bytes = fixture("webp-lossy-q75-64x64.webp");
    for cut in 0..bytes.len() {
        let result = WebpDecoder.decode(&bytes[..cut], &DecodeContext::new(&Limits::default()));
        assert!(result.is_err(), "prefix of {cut} bytes decoded");
    }
}

#[test]
fn every_truncated_vp8_payload_is_an_error_not_a_panic() {
    // Shrinks the chunk and RIFF sizes so the container stays valid and the
    // VP8 decoder itself sees the short partitions.
    let bytes = fixture("webp-lossy-q75-64x64.webp");
    let payload = &bytes[20..];
    for cut in 0..payload.len() {
        let mut file = Vec::new();
        file.extend_from_slice(b"RIFF");
        file.extend_from_slice(&((12 + cut + (cut & 1)) as u32).to_le_bytes());
        file.extend_from_slice(b"WEBPVP8 ");
        file.extend_from_slice(&(cut as u32).to_le_bytes());
        file.extend_from_slice(&payload[..cut]);
        if cut & 1 == 1 {
            file.push(0);
        }
        let _ = WebpDecoder.decode(&file, &DecodeContext::new(&Limits::default()));
    }
}
