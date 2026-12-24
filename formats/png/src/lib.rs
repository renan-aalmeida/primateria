#![deny(unsafe_code)]
//! Primateria PNG format crate. Decoder: every colour type and bit depth, plain or
//! Adam7 interlaced, and APNG.
//! Encoder: any pixel format, written as 8-bit gray, gray + alpha, RGB or RGBA
//! (the smallest that holds the pixels), non-interlaced, a filter chosen per row; an
//! animation as an APNG.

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
