#![deny(unsafe_code)]
//! Midas JPEG format crate. Baseline sequential Huffman (`SOF0`) only.

mod probe;

pub use probe::JpegProbe;
