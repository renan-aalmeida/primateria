#![deny(unsafe_code)]
//! Midas JPEG format crate. Baseline sequential Huffman (`SOF0`) only.
//!
//! Decoding produces `Rgba8`; grayscale is replicated to RGB and alpha is
//! always 255. Chroma upsampling is nearest-neighbour (sample replication),
//! which differs from libjpeg's "fancy" triangle filter, so subsampled
//! fixtures are compared to the oracle with tolerances rather than for
//! byte equality. Encoding accepts `Rgba8` only and emits a 4:4:4 baseline
//! JPEG with the Annex K tables at quality 90.

mod bitreader;
mod colour;
mod decoder;
mod encoder;
mod fdct;
#[cfg(test)]
mod fixture_gen;
mod huffman;
mod idct;
mod marker;
mod probe;
mod quant;

pub use decoder::JpegDecoder;
pub use encoder::JpegEncoder;
pub use probe::JpegProbe;
