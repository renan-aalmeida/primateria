#![deny(unsafe_code)]
//! Midas WebP format crate. VP8L (lossless) decode and encode in this slice.

mod bitreader;
mod bitwriter;
mod container;
mod decoder;
mod encoder;
mod huffman;
mod huffman_writer;
mod matcher;
mod probe;
mod transforms;
mod vp8;

pub use decoder::WebpDecoder;
pub use encoder::WebpEncoder;
pub use probe::WebpProbe;
