#![deny(unsafe_code)]
//! Bench-only harness shared by the `decode` and `encode` Criterion targets.
//!
//! Everything here is measurement setup: fixtures are read from `tests/fixtures/`,
//! the synthetic image is generated deterministically in code, and dimensions are
//! pinned so two runs on the same machine are comparable.

use primateria_core::{Image, ImageBuffer, Object};

/// Synthetic decode input edge, all six formats.
pub const DECODE_SIZE: u32 = 1024;
/// Synthetic encode input edge, five formats.
pub const ENCODE_SIZE: u32 = 1024;
/// VP8L encode is the slowest path; 0.25 MP keeps a bench run bounded.
pub const WEBP_ENCODE_SIZE: u32 = 512;
/// PNG has no committed fixture; 64² matches fixture scale.
pub const SMALL_SIZE: u32 = 64;

/// Reads `tests/fixtures/<name>`; panics with the resolved path on error.
pub fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/../tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {path}: {e}"))
}

/// Deterministic Rgba8 image, identical bytes on every platform and run.
pub fn synthetic_image(size: u32) -> Object<'static> {
    let mut data = Vec::with_capacity(size as usize * size as usize * 4);
    let mut state: u32 = 0x2545_F491;
    for y in 0..size {
        for x in 0..size {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let noise = ((state >> 24) as u8) & 0x1F;
            let r = ((x * 255) / size) as u8 ^ noise;
            let g = ((y * 255) / size) as u8;
            let b = (((x + y) * 255) / (2 * size)) as u8 ^ (noise << 1);
            data.extend_from_slice(&[r, g, b, 255]);
        }
    }
    Object::Image(Image::new(
        ImageBuffer::rgba8(size, size, data).expect("synthetic buffer"),
    ))
}

/// Pixels in a decoded object; panics on a non-image.
pub fn pixel_count(object: &Object) -> u64 {
    object
        .as_image()
        .expect("bench input is an image")
        .buffer
        .pixel_count()
}
