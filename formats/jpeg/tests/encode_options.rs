//! `EncodeOptions` quality and background, checked through the `image` crate oracle.
//!
//! `photo-like.png` (128x96) comes from
//! `ffmpeg -f lavfi -i "testsrc2=size=128x96:rate=1" -vf "gblur=sigma=0.6,noise=alls=10:all_seed=7,format=rgb24" -frames:v 1 -pix_fmt rgb24`.
//! `photo-like-q90.jpg` is that image through `JpegEncoder` with default options,
//! written before quality and background existed.

use midas_core::{
    DecodeContext, Decoder, EncodeOptions, Encoder, Error, Image, ImageBuffer, Limits, Object,
};
use midas_format_jpeg::{JpegDecoder, JpegEncoder};

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn photo() -> (u32, u32, Vec<u8>) {
    let image = image::load_from_memory(&fixture("photo-like.png"))
        .expect("oracle decodes the png")
        .to_rgba8();
    (image.width(), image.height(), image.into_raw())
}

fn encode(width: u32, height: u32, rgba: Vec<u8>, opts: &EncodeOptions) -> Result<Vec<u8>, Error> {
    let buffer = ImageBuffer::rgba8(width, height, rgba).unwrap();
    JpegEncoder.encode(&Object::Image(Image::new(buffer)), opts)
}

fn photo_at(quality: u8) -> Vec<u8> {
    let (width, height, rgba) = photo();
    encode(
        width,
        height,
        rgba,
        &EncodeOptions::default().with_quality(quality),
    )
    .unwrap()
}

fn oracle_rgba(jpeg: &[u8]) -> Vec<u8> {
    image::load_from_memory(jpeg)
        .expect("oracle decodes our jpeg")
        .to_rgba8()
        .into_raw()
}

/// Mean absolute difference over the RGB channels.
fn mean_error(source: &[u8], decoded: &[u8]) -> f64 {
    assert_eq!(source.len(), decoded.len());
    let mut total = 0u64;
    for (a, b) in source
        .as_chunks::<4>()
        .0
        .iter()
        .zip(decoded.as_chunks::<4>().0)
    {
        for channel in 0..3 {
            total += u64::from(a[channel].abs_diff(b[channel]));
        }
    }
    total as f64 / (source.len() / 4 * 3) as f64
}

#[test]
fn opaque_default_output_is_unchanged() {
    let (width, height, rgba) = photo();
    let golden = fixture("photo-like-q90.jpg");
    let default = encode(width, height, rgba.clone(), &EncodeOptions::default()).unwrap();
    assert!(default == golden, "default output drifted from the fixture");
    // A custom background must not touch opaque pixels.
    let opts = EncodeOptions::default()
        .with_quality(90)
        .with_background([1, 2, 3]);
    assert!(encode(width, height, rgba, &opts).unwrap() == golden);
}

#[test]
fn lower_quality_is_smaller() {
    let q50 = photo_at(50).len();
    let q95 = photo_at(95).len();
    println!("photo-like.png: q50 {q50} bytes, q95 {q95} bytes");
    assert!(q50 < q95, "q50 {q50} bytes, q95 {q95} bytes");
}

#[test]
fn error_shrinks_as_quality_rises() {
    let (_, _, source) = photo();
    let mut previous = f64::INFINITY;
    for quality in [1u8, 10, 25, 50, 75, 90, 95, 100] {
        let jpeg = photo_at(quality);
        let error = mean_error(&source, &oracle_rgba(&jpeg));
        println!(
            "q{quality}: {} bytes, mean abs error {error:.3}",
            jpeg.len()
        );
        assert!(error < previous, "q{quality}: {error:.3} >= {previous:.3}");
        previous = error;
    }
}

#[test]
fn extreme_qualities_encode_and_decode() {
    let (width, height, _) = photo();
    for quality in [1u8, 100] {
        let jpeg = photo_at(quality);
        assert_eq!(oracle_rgba(&jpeg).len(), (width * height * 4) as usize);
        let ours = JpegDecoder
            .decode(&jpeg, &DecodeContext::new(&Limits::default()))
            .expect("our decoder reads it back");
        let image = ours.as_image().unwrap();
        assert_eq!((image.buffer.width, image.buffer.height), (width, height));
    }
}

#[test]
fn direct_call_rejects_quality_out_of_range() {
    for quality in [0u8, 101] {
        let opts = EncodeOptions::default().with_quality(quality);
        let err = encode(1, 1, vec![0, 0, 0, 255], &opts).unwrap_err();
        assert!(
            matches!(err, Error::InvalidOption("quality must be 1..=100")),
            "{err:?}"
        );
    }
}

/// A flat 16x16 image decodes to (nearly) its own colour.
fn flat_decoded(rgba: [u8; 4], opts: &EncodeOptions) -> [u8; 3] {
    let jpeg = encode(16, 16, rgba.repeat(16 * 16), opts).unwrap();
    let decoded = oracle_rgba(&jpeg);
    [decoded[0], decoded[1], decoded[2]]
}

fn assert_close(actual: [u8; 3], expected: [u8; 3]) {
    for channel in 0..3 {
        assert!(
            actual[channel].abs_diff(expected[channel]) <= 2,
            "{actual:?} vs {expected:?}"
        );
    }
}

#[test]
fn transparent_pixels_take_the_background() {
    let transparent = [200, 100, 50, 0];
    assert_close(
        flat_decoded(transparent, &EncodeOptions::default()),
        [255, 255, 255],
    );
    let opts = EncodeOptions::default().with_background([10, 20, 30]);
    assert_close(flat_decoded(transparent, &opts), [10, 20, 30]);
    // Half alpha: (c*128 + bg*127 + 127) / 255 per channel.
    assert_close(
        flat_decoded([200, 100, 50, 128], &EncodeOptions::default()),
        [227, 177, 152],
    );
}
