#![deny(unsafe_code)]
//! Midas QOI format crate: decode "Quite OK Image" files, per the one-page
//! QOI specification (<https://qoiformat.org/qoi-specification.pdf>).
//!
//! Decoding gives `Rgba8` for 4-channel files and `Rgb8` for 3-channel ones,
//! with `ColorSpace::Srgb` (colorspace 0) or `ColorSpace::LinearSrgb` (1). The
//! end marker is optional: the reference decoder and ffmpeg never read it.

mod decoder;
mod header;
mod probe;

pub use decoder::QoiDecoder;
pub use probe::QoiProbe;
