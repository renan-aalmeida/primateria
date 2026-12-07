#![deny(unsafe_code)]
//! Midas PNG format crate. Decoder: 8-bit, all colour types, non-interlaced.
//! Encoder: `Rgba8`, non-interlaced, filter 0.

mod chunk;
mod crc;
mod decoder;
mod encoder;
mod probe;
mod reader;
mod unfilter;

pub use decoder::PngDecoder;
pub use encoder::{PngEncoder, PNG_SIGNATURE};
pub use probe::PngProbe;
