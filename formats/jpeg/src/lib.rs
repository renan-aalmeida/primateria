#![deny(unsafe_code)]
//! Primateria JPEG format crate. Decodes 8-bit Huffman-coded sequential
//! (`SOF0`/`SOF1`, interleaved or not) and progressive (`SOF2`) JPEG;
//! arithmetic coding, 12-bit, lossless, hierarchical and CMYK are refused
//! as unsupported.
//!
//! Decoding produces `Rgba8`; grayscale is replicated to RGB and alpha is
//! always 255. Chroma upsampling is nearest-neighbour (sample replication),
//! which differs from libjpeg's "fancy" triangle filter, so subsampled
//! fixtures are compared to the oracle with tolerances rather than for
//! byte equality. The first `APP1` `Exif` segment fills `meta.exif` and
//! `meta.orientation`; the pixels stay as stored. Encoding accepts every pixel
//! format, composites alpha onto `EncodeOptions::background` (white by
//! default) and emits a 4:4:4 baseline JPEG with the Annex K tables scaled to
//! `EncodeOptions::quality` (default 90).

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
