#![deny(unsafe_code)]
//! Primateria WebP format crate: decodes VP8L, VP8 and VP8X (with ALPH) files;
//! encodes VP8L, and VP8 with ALPH when a quality is given. Animations included.

mod alpha;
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
