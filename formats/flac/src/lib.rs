#![deny(unsafe_code)]
//! Midas FLAC format crate: decode and encode native FLAC (RFC 9639,
//! <https://www.rfc-editor.org/rfc/rfc9639>). Ogg FLAC is not this format.
//!
//! Decoding reads every subframe type (CONSTANT, VERBATIM, FIXED orders 0–4,
//! LPC orders 1–32), wasted bits, Rice partitions with 4- and 5-bit
//! parameters and escapes, the four stereo modes, fixed and variable block
//! sizes and depths of 4 to 32 bits. Both CRCs are checked; the MD5 is not.
//! Other depths than 8/16/24/32 are left-justified into the next container.

mod bits;
mod decoder;
mod probe;

pub use decoder::FlacDecoder;
pub use probe::FlacProbe;
