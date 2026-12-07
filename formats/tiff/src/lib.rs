#![deny(unsafe_code)]
//! Midas TIFF format crate: decode baseline strip TIFF, encode baseline little-endian TIFF.
//!
//! Decoding accepts classic little- and big-endian TIFFs (`II*\0`, `MM\0*`, magic
//! 42) with strip data: 8 bits per sample, 1..=4 samples per pixel, photometric
//! WhiteIsZero/BlackIsZero/RGB/Palette, compression none (1), LZW (5), PackBits
//! (32773) or Deflate (8, legacy 32946), and `ExtraSamples` 1 (associated, which
//! is un-premultiplied) or 2 (unassociated). Output is always `Rgba8` with
//! `ColorSpace::Srgb` and default metadata. Only the first IFD is read.
//!
//! BigTIFF is identified by the probe but rejected by the decoder with
//! `UnsupportedFeature("tiff: BigTIFF")`. Tiles, planar data, 1/2/4/16/32-bit and
//! float samples, CMYK/YCbCr/CIELab photometrics, JPEG/CCITT/SGILOG compression,
//! predictors, fill orders other than 1 and orientations other than 1 are
//! rejected with named `UnsupportedFeature` errors rather than decoded.
//!
//! Encoding accepts `Rgb8` and `Rgba8` only and writes one deterministic,
//! uncompressed, little-endian strip (`RowsPerStrip = height`, `Photometric = 2`,
//! `PlanarConfiguration = 1`, `ExtraSamples = 2` for RGBA). `BitsPerSample`
//! follows the IFD and the pixel data starts at offset 140 for RGB and 154 for
//! RGBA; bytes are copied top-down with no metadata.

mod decoder;
mod deflate;
mod encoder;
#[cfg(test)]
mod fixture_gen;
mod header;
mod lzw;
mod packbits;
mod probe;
mod raster;
mod tags;

pub use decoder::TiffDecoder;
pub use encoder::TiffEncoder;
pub use probe::TiffProbe;
