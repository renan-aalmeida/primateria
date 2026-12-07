#![deny(unsafe_code)]
//! Midas WebP format crate. VP8L (lossless) only in this slice.

mod bitreader;
mod container;
mod decoder;
mod huffman;
mod probe;
mod transforms;

pub use decoder::WebpDecoder;
pub use probe::WebpProbe;
