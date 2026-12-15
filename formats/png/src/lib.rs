#![deny(unsafe_code)]
//! Midas PNG format crate. Decoder: every colour type and bit depth, plain or
//! Adam7 interlaced.
//! Encoder: any pixel format written as `Rgba8`, non-interlaced, filter 0.

mod chunk;
mod crc;
mod decoder;
mod encoder;
#[cfg(test)]
mod fixture_gen;
mod probe;
mod reader;
mod unfilter;

pub use decoder::PngDecoder;
pub use encoder::{PngEncoder, PNG_SIGNATURE};
pub use probe::PngProbe;
