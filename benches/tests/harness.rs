#![deny(unsafe_code)]
use primateria_benches::{fixture, pixel_count, synthetic_image, SMALL_SIZE};
use primateria_core::PixelFormat;

#[test]
fn fixture_reads_committed_bytes() {
    let bytes = fixture("bmp-rgb24.bmp");
    assert_eq!(bytes.len(), 6862);
    assert_eq!(&bytes[..2], b"BM");
}

#[test]
fn synthetic_image_is_deterministic_and_diverse() {
    let a = synthetic_image(SMALL_SIZE);
    let b = synthetic_image(SMALL_SIZE);
    let image = a.as_image().expect("image object");
    assert_eq!(image.buffer.format, PixelFormat::Rgba8);
    assert_eq!(image.buffer.width, SMALL_SIZE);
    assert_eq!(
        pixel_count(&a),
        u64::from(SMALL_SIZE) * u64::from(SMALL_SIZE)
    );
    assert_eq!(a, b, "synthetic image must be byte-identical across calls");

    let mut seen = [false; 256];
    for &byte in &image.buffer.data {
        seen[byte as usize] = true;
    }
    assert!(
        seen.iter().filter(|s| **s).count() >= 200,
        "too few distinct bytes"
    );
    assert!(
        image.buffer.data.chunks(4).all(|px| px[3] == 255),
        "alpha must be opaque"
    );
}
