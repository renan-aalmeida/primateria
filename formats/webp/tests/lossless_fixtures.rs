//! Oracle differential tests on the committed VP8L fixtures.

use primateria_core::{DecodeContext, Decoder, EncodeOptions, Encoder, Limits};
use primateria_format_png::PngEncoder;
use primateria_format_webp::{WebpDecoder, WebpEncoder};

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn our_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let object = WebpDecoder
        .decode(bytes, &DecodeContext::new(&Limits::default()))
        .expect("decode");
    let image = object.as_image().expect("image object");
    (
        image.buffer.width,
        image.buffer.height,
        image.buffer.data.clone(),
    )
}

fn assert_matches_oracle(bytes: &[u8]) {
    let (width, height, data) = our_rgba(bytes);
    let oracle = image::load_from_memory(bytes)
        .expect("oracle decode")
        .to_rgba8();
    assert_eq!(width, oracle.width());
    assert_eq!(height, oracle.height());
    let oracle_data = oracle.as_raw();
    assert_eq!(data.len(), oracle_data.len());
    if data != *oracle_data {
        let first = data
            .iter()
            .zip(oracle_data.iter())
            .position(|(a, b)| a != b)
            .unwrap_or(0);
        panic!(
            "first differing byte at index {first}: ours={} oracle={}",
            data[first], oracle_data[first]
        );
    }
}

#[test]
fn fixture_has_vp8l_fourcc() {
    let lossless = fixture("lossless.webp");
    assert_eq!(&lossless[0..4], b"RIFF");
    assert_eq!(&lossless[8..12], b"WEBP");
    assert_eq!(&lossless[12..16], b"VP8L");
}

#[test]
fn lossless_fixture_matches_oracle() {
    assert_matches_oracle(&fixture("lossless.webp"));
}

#[test]
fn palette_fixture_matches_oracle() {
    assert_matches_oracle(&fixture("palette.webp"));
}

#[test]
fn png_roundtrip_matches_oracle() {
    let bytes = fixture("lossless.webp");
    let object = WebpDecoder
        .decode(&bytes, &DecodeContext::new(&Limits::default()))
        .expect("decode");
    let png = PngEncoder
        .encode(&object, &EncodeOptions::default())
        .expect("encode png");
    let from_png = image::load_from_memory(&png)
        .expect("oracle decodes our png")
        .to_rgba8();
    let from_webp = image::load_from_memory(&bytes)
        .expect("oracle decodes the webp")
        .to_rgba8();
    assert_eq!(from_png.as_raw(), from_webp.as_raw());
}

#[test]
fn our_encoder_round_trips_the_fixtures() {
    for name in ["lossless.webp", "palette.webp"] {
        let bytes = fixture(name);
        let decoded = WebpDecoder
            .decode(&bytes, &DecodeContext::new(&Limits::default()))
            .expect("decode fixture");

        let webp = WebpEncoder
            .encode(&decoded, &EncodeOptions::default())
            .expect("encode webp");
        let redecoded = WebpDecoder
            .decode(&webp, &DecodeContext::new(&Limits::default()))
            .expect("decode our webp");
        assert_eq!(decoded, redecoded, "{name} changed on a re-encode");

        let image = redecoded.as_image().expect("image object");
        let oracle = image::load_from_memory(&webp)
            .expect("oracle decodes our webp")
            .to_rgba8();
        assert_eq!(image.buffer.width, oracle.width(), "{name}");
        assert_eq!(image.buffer.height, oracle.height(), "{name}");
        assert_eq!(image.buffer.data, oracle.as_raw().as_slice(), "{name}");
    }
}

/// Crops of the Kodak photo kodim23 written by libwebp, which bounds a prefix
/// code's length list with `max_symbol` (Primateria's own encoder never does):
/// `ffmpeg -i kodim23.png -vf crop=N:N:300:200 -c:v libwebp -lossless 1 -frames:v 1 -fflags +bitexact`
/// with ffmpeg 6.0, N = 32 and 64.
#[test]
fn libwebp_files_that_bound_code_lengths_match_oracle() {
    for name in [
        "webp-libwebp-lossless-32x32.webp",
        "webp-libwebp-lossless-64x64.webp",
    ] {
        assert_matches_oracle(&fixture(name));
    }
}
