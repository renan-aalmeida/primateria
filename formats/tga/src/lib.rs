#![deny(unsafe_code)]
//! Midas TGA format crate: Truevision Targa decode.
//!
//! TGA has no magic number. `TgaProbe` answers `Weak` for a header the decoder
//! accepts on an input long enough to hold it, and `Certain` only when the
//! TGA 2.0 footer (`TRUEVISION-XFILE.\0`) also ends the input, so formats with
//! a real signature win.
//!
//! Decoding accepts image types 1/9 (colour-mapped, 8-bit indices into 15, 16,
//! 24 or 32-bit entries), 2/10 (truecolour 15, 16, 24 or 32-bit) and 3/11
//! (grey 8 or 16-bit), raw or RLE, in all four origins. Output is `Rgb8` or
//! `Rgba8` for colour and `Gray8` or `GrayAlpha8` for grey:
//!
//! - 32-bit pixels and 16-bit grey use their alpha byte when the descriptor's
//!   alpha bits are > 0; 15/16-bit pixels use their attribute bit as alpha only
//!   when the alpha bits are exactly 1.
//! - An extension area reached through the footer with Attributes Type 0, 1 or
//!   2 ("no alpha" or "undefined") drops alpha. Type 4 (premultiplied) is
//!   returned as stored.
//! - 5-bit channels scale with `(v * 255 + 15) / 31`.

mod decoder;
#[cfg(test)]
mod fixture_gen;
mod header;
mod probe;

pub use decoder::TgaDecoder;
pub use probe::TgaProbe;
