#![deny(unsafe_code)]
//! Midas JPEG format crate. Baseline sequential Huffman (`SOF0`) only.
//!
//! Decoding produces `Rgba8`; grayscale is replicated to RGB and alpha is
//! always 255.

mod bitreader;
mod colour;
mod decoder;
mod huffman;
mod idct;
mod marker;
mod probe;
mod quant;

pub use decoder::JpegDecoder;
pub use probe::JpegProbe;
