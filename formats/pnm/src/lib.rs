#![deny(unsafe_code)]
//! Primateria PNM format crate: PBM, PGM, PPM and PAM (Netpbm).
//!
//! Decoding reads the first image of a P1-P7 file. `#` comments run to the
//! end of the line wherever whitespace is allowed, in the header and in plain
//! (ASCII) rasters; a comment right after a number ends it, as in libnetpbm.
//! maxval is 1..=65535; binary samples take two big-endian bytes above 255.
//! Every sample is scaled to 8 bits with `(v * 255 + maxval / 2) / maxval`.
//! Bitmaps (P1, P4: 1 is black) and greys give `Gray8`, PAM grey+alpha
//! `GrayAlpha8`, RGB `Rgb8` and RGBA `Rgba8`; the colour space follows the
//! pixel format, as `Image::new` sets it.
//!
//! PAM (P7) takes WIDTH, HEIGHT, DEPTH, MAXVAL, an optional TUPLTYPE
//! (BLACKANDWHITE, GRAYSCALE, RGB and their `_ALPHA` forms) and ENDHDR.
//! Without a TUPLTYPE, DEPTH 1-4 means grey, grey+alpha, RGB, RGBA. Any
//! other DEPTH/TUPLTYPE pair is `UnsupportedFeature`.
//!
//! Encoding accepts every pixel format and writes maxval 255: P5 (grey) or
//! P6 (colour) when every alpha value is 255, else P7 with
//! `TUPLTYPE GRAYSCALE_ALPHA` or `RGB_ALPHA`.

mod decoder;
mod encoder;
#[cfg(test)]
mod fixture_gen;
mod header;
mod probe;

pub use decoder::PnmDecoder;
pub use encoder::PnmEncoder;
pub use probe::PnmProbe;
