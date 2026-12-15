//! Differential tests against the `image` crate (zune-jpeg) oracle.

use midas_core::{Decoder, EncodeOptions, Encoder, Error, Image, ImageBuffer, Limits, Object};
use midas_format_jpeg::{JpegDecoder, JpegEncoder};

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn our_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let object = JpegDecoder
        .decode(bytes, &Limits::default())
        .expect("our decoder accepts the fixture");
    let image = object.as_image().expect("image object");
    (
        image.buffer.width,
        image.buffer.height,
        image.buffer.data.clone(),
    )
}

fn oracle_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let image = image::load_from_memory(bytes)
        .expect("oracle decodes the fixture")
        .to_rgba8();
    (image.width(), image.height(), image.as_raw().clone())
}

/// Max absolute difference and mean absolute difference over the RGB channels.
fn diff_stats(ours: &[u8], oracle: &[u8]) -> (u32, f64) {
    assert_eq!(ours.len(), oracle.len(), "buffer lengths differ");
    let mut max = 0u32;
    let mut total = 0u64;
    let mut count = 0u64;
    for (our_pixel, oracle_pixel) in ours
        .as_chunks::<4>()
        .0
        .iter()
        .zip(oracle.as_chunks::<4>().0.iter())
    {
        for channel in 0..3 {
            let diff = u32::from(our_pixel[channel].abs_diff(oracle_pixel[channel]));
            max = max.max(diff);
            total += u64::from(diff);
            count += 1;
        }
    }
    (max, total as f64 / count as f64)
}

fn assert_matches_oracle(name: &str, max_allowed: u32, mean_allowed: f64) {
    let bytes = fixture(name);
    let (width, height, ours) = our_rgba(&bytes);
    let (oracle_width, oracle_height, oracle) = oracle_rgba(&bytes);
    assert_eq!(width, oracle_width);
    assert_eq!(height, oracle_height);
    let (max, mean) = diff_stats(&ours, &oracle);
    assert!(
        max <= max_allowed && mean <= mean_allowed,
        "{name}: max {max} (<= {max_allowed}), mean {mean:.3} (<= {mean_allowed})"
    );
}

#[test]
fn baseline_444_matches_oracle() {
    assert_matches_oracle("baseline-444.jpg", 2, 1.0);
}

#[test]
fn grayscale_matches_oracle() {
    assert_matches_oracle("gray.jpg", 2, 1.0);
}

#[test]
fn baseline_420_matches_oracle() {
    // Nearest-neighbour versus the oracle's fancy upsampling.
    assert_matches_oracle("baseline-420.jpg", 16, 2.0);
}

fn gradient_rgba(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let r = (x * 255 / (width - 1)) as u8;
            let g = (y * 255 / (height - 1)) as u8;
            let b = (((x + y) * 255) / (width + height - 2)) as u8;
            data.extend_from_slice(&[r, g, b, 255]);
        }
    }
    data
}

#[test]
fn encoder_round_trips_through_the_oracle() {
    let (width, height) = (48u32, 40u32);
    let source = gradient_rgba(width, height);
    let buffer = ImageBuffer::rgba8(width, height, source.clone()).unwrap();
    let object = Object::Image(Image::new(buffer));
    let jpeg = JpegEncoder
        .encode(&object, &EncodeOptions::default())
        .expect("encode");
    assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);

    let decoded = image::load_from_memory(&jpeg)
        .expect("oracle decodes our jpeg")
        .to_rgba8();
    assert_eq!(decoded.width(), width);
    assert_eq!(decoded.height(), height);
    let (max, mean) = diff_stats(&source, decoded.as_raw());
    assert!(mean <= 3.0, "mean abs error {mean:.3}, max {max}");
}

fn find_sof0(bytes: &[u8]) -> usize {
    bytes
        .windows(2)
        .position(|window| window == [0xFF, 0xC0])
        .expect("SOF0 marker")
}

#[test]
fn patched_sof0_as_progressive_has_an_invalid_scan() {
    // A sequential scan (Ss = 0, Se = 63) is not a valid progressive scan.
    let mut bytes = fixture("baseline-444.jpg");
    let sof = find_sof0(&bytes);
    bytes[sof + 1] = 0xC2;
    let err = JpegDecoder.decode(&bytes, &Limits::default()).unwrap_err();
    assert!(matches!(
        err,
        Error::Corrupt("jpeg: invalid scan parameters")
    ));
}

#[test]
fn patched_sof0_is_rejected_as_arithmetic() {
    let mut bytes = fixture("baseline-444.jpg");
    let sof = find_sof0(&bytes);
    bytes[sof + 1] = 0xC9;
    let err = JpegDecoder.decode(&bytes, &Limits::default()).unwrap_err();
    assert!(matches!(
        err,
        Error::UnsupportedFeature("jpeg: arithmetic-coded JPEG")
    ));
}

#[test]
fn random_buffers_never_panic() {
    let mut state = 0x1234_5678u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state
    };
    for _ in 0..1_000 {
        let length = 3 + (next() % 80) as usize;
        let mut buffer = vec![0u8; length];
        buffer[0] = 0xFF;
        buffer[1] = 0xD8;
        buffer[2] = 0xFF;
        for byte in &mut buffer[3..] {
            *byte = next() as u8;
        }
        // Must return Ok or Err, never panic.
        let _ = JpegDecoder.decode(&buffer, &Limits::default());
    }
}
