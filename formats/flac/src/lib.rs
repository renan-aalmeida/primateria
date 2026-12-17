#![deny(unsafe_code)]
//! Primateria FLAC format crate: decode and encode native FLAC (RFC 9639,
//! <https://www.rfc-editor.org/rfc/rfc9639>). Ogg FLAC is not this format.
//!
//! Decoding reads every subframe type (CONSTANT, VERBATIM, FIXED orders 0–4,
//! LPC orders 1–32), wasted bits, Rice partitions with 4- and 5-bit
//! parameters and escapes, the four stereo modes, fixed and variable block
//! sizes and depths of 4 to 32 bits. Both CRCs are checked; the MD5 is not.
//! Other depths than 8/16/24/32 are left-justified into the next container.
//!
//! Encoding writes `U8`, `I16`, `I24` and `I32` audio as 8-, 16-, 24- and
//! 32-bit FLAC in 4096-sample blocks. Each subframe is the smallest of
//! CONSTANT, VERBATIM and FIXED orders 0–4 (Rice partition orders 0–8, the
//! best parameter or an escape per partition), after removing wasted bits;
//! each stereo frame takes the smallest of the four channel modes. No LPC.

mod bits;
mod decoder;
mod encoder;
mod probe;

pub use decoder::FlacDecoder;
pub use encoder::FlacEncoder;
pub use probe::FlacProbe;
