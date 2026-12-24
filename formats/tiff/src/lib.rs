#![deny(unsafe_code)]
//! Primateria TIFF format crate: decode classic TIFF, encode baseline little-endian TIFF.
//!
//! Decoding accepts classic little- and big-endian TIFFs (`II*\0`, `MM\0*`, magic
//! 42) in strips or tiles (partial edge tiles included), chunky or planar
//! (`PlanarConfiguration` 2): 8 or 16 unsigned bits per sample, 1..=4 samples
//! per pixel, photometric WhiteIsZero/BlackIsZero/RGB/Palette (8-bit) and YCbCr
//! (8-bit; `YCbCrSubSampling` 1, 2 or 4 with chroma replicated over its block,
//! `YCbCrCoefficients` and `ReferenceBlackWhite`), compression none (1), LZW
//! (5), PackBits (32773) or Deflate (8, legacy 32946), `Predictor` 2, and
//! `ExtraSamples` 1 (associated, which is un-premultiplied) or 2 (unassociated).
//! 16-bit samples are rounded to 8 bits as `(v + 128) / 257`. Output is always
//! `Rgba8` with `ColorSpace::Srgb`. `meta.orientation` comes from the
//! `Orientation` tag, with the pixels left as stored (an unreadable or
//! out-of-range value reads as 1); `meta.icc` from `ICCProfile` and
//! `meta.dpi` from `XResolution`/`YResolution`. Pages after the first become the
//! image's `sequence`.
//!
//! BigTIFF is identified by the probe but rejected by the decoder with
//! `UnsupportedFeature("tiff: BigTIFF")`. 1/2/4/32-bit, signed and float
//! samples, 16-bit palette and YCbCr, CMYK/CIELab photometrics,
//! JPEG/CCITT/SGILOG compression, the floating-point predictor, planar data or
//! a predictor with subsampled YCbCr and fill orders other than 1 are
//! rejected with named `UnsupportedFeature` errors rather than decoded.
//!
//! Encoding accepts every pixel format (gray is written as RGB) and writes one
//! deterministic, uncompressed, little-endian strip (`RowsPerStrip = height`, `Photometric = 2`,
//! `PlanarConfiguration = 1`, `ExtraSamples = 2` for RGBA). `BitsPerSample`
//! follows the IFD and the pixel data starts at offset 140 for RGB and 154 for
//! RGBA when there is no metadata; `meta.dpi` and an RGB `meta.icc` add their
//! tags and move it back. Bytes are copied top-down; EXIF is not written.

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
