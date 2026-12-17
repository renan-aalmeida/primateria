#![deny(unsafe_code)]
//! Primateria QOI format crate: decode and encode "Quite OK Image" files, per the
//! one-page QOI specification (<https://qoiformat.org/qoi-specification.pdf>).
//!
//! Decoding gives `Rgba8` for 4-channel files and `Rgb8` for 3-channel ones,
//! with `ColorSpace::Srgb` (colorspace 0) or `ColorSpace::LinearSrgb` (1). The
//! end marker is optional: the reference decoder and ffmpeg never read it.
//!
//! Encoding follows the reference encoder's op priority (run, index,
//! diff/luma, rgb/rgba), so its output is byte-identical to `qoi.h` and
//! ffmpeg's. Formats with alpha are written as 4 channels, the rest as 3.

mod decoder;
mod encoder;
#[cfg(test)]
mod fixture_gen;
mod header;
mod probe;

pub use decoder::QoiDecoder;
pub use encoder::QoiEncoder;
pub use probe::QoiProbe;
