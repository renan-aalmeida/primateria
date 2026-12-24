#![deny(unsafe_code)]
//! Primateria GIF format crate: GIF87a/GIF89a decode, GIF89a encode, animations
//! included.
//!
//! Decoding accepts `GIF87a` and `GIF89a`, reads the logical screen, a global
//! or local colour table, LZW-compressed image data, interlace ordering and
//! Graphic Control Extension transparency, and returns `Rgba8` at the logical
//! screen size with `ColorSpace::Srgb`.
//!
//! Later frames become the image's `sequence`. One that cannot be read ends the
//! animation there and sets `more`.
//!
//! Encoding accepts any `PixelFormat` and writes a GIF89a frame with a global
//! colour table: the exact palette when there are at most 256 distinct colours,
//! otherwise a deterministic median cut to 256. Alpha below 128 maps to a single
//! transparent index. Each later frame of an animation has a table of its own.

mod decoder;
mod encoder;
#[cfg(test)]
mod fixture_gen;
mod lzw;
mod palette;
mod probe;
mod reader;

pub use decoder::GifDecoder;
pub use encoder::GifEncoder;
pub use probe::GifProbe;
