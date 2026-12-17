#![deny(unsafe_code)]
//! Primateria ICO format crate: Windows icons (`.ico`) and cursors (`.cur`).
//!
//! Decoding picks one directory entry: the largest area (a stored 0 means
//! 256), then the highest bit depth, then the first. A PNG payload is handed
//! to the registered PNG decoder through `DecodeContext::decode_nested` and
//! converted to `Rgba8`; without a registry it is
//! `UnsupportedFeature("nested image")`. Any other payload is a `BI_RGB` DIB
//! of 1, 4, 8, 24 or 32 bpp: below 32 bpp alpha comes from the AND mask, at
//! 32 bpp from the alpha channel, unless that is all 0. A 32-bpp DIB whose
//! alpha is not all 0 may leave the mask out or cut it short; otherwise a
//! missing mask is `Corrupt("ico: truncated data")`. A cursor decodes like an
//! icon; its hotspot is ignored. Output is `Rgba8`.
//!
//! Encoding accepts every pixel format up to 256x256 and writes a
//! deterministic single-image ICO with a 32-bpp BGRA DIB and an AND mask set
//! where alpha is 0.

mod decoder;
mod dir;
mod encoder;
#[cfg(test)]
mod fixture_gen;
mod probe;

pub use decoder::IcoDecoder;
pub use encoder::IcoEncoder;
pub use probe::IcoProbe;
