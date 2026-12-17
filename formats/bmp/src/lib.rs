#![deny(unsafe_code)]
//! Primateria BMP format crate: decode every common BMP variant, encode 32-bpp V4.
//!
//! Decoding accepts `BITMAPCOREHEADER` (12 bytes, 1/4/8/24 bpp) and
//! `BITMAPINFOHEADER`/V2/V3/V4/V5 (40/52/56/108/124 bytes, 1/4/8/16/24/32
//! bpp) with `BI_RGB`, `BI_BITFIELDS`, `BI_RLE8` and `BI_RLE4`, bottom-up or
//! top-down rows, palettes, arbitrary contiguous channel masks and an optional
//! alpha mask. Output is always `Rgba8` with `ColorSpace::Srgb`.
//!
//! `BI_JPEG` and `BI_PNG` pixel data is handed to the registered JPEG or PNG
//! decoder through `DecodeContext::decode_nested` and returned as that decoder
//! returns it; its size must match the BMP header's. Without a registry it is
//! `UnsupportedFeature("nested image")`.
//!
//! A 32-bpp `BI_RGB` image forces alpha to 255: legacy files store junk in the
//! fourth byte, and only an explicit `BI_BITFIELDS` alpha mask is honoured.
//!
//! Encoding accepts every pixel format and writes a deterministic 32-bpp
//! `BITMAPV4HEADER` `BI_BITFIELDS` file (`bfOffBits = 134`, masks both inside
//! the V4 header and in the 12-byte block after it) so alpha survives.

mod decoder;
mod encoder;
#[cfg(test)]
mod fixture_gen;
mod header;
mod masks;
mod palette;
mod probe;
mod rle;

pub use decoder::BmpDecoder;
pub use encoder::BmpEncoder;
pub use probe::BmpProbe;
