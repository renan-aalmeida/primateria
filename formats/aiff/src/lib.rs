#![deny(unsafe_code)]
//! Midas AIFF and AIFF-C audio format crate, per Apple's "Audio Interchange
//! File Format" 1.3 and the AIFF-C draft of 1991.
//!
//! Decoding reads integer PCM of 1 to 32 bits. Samples are stored
//! left-justified in whole bytes, so 1–8 bits give `U8` (signed AIFF bytes
//! plus 128), 9–16 give `I16`, 17–24 give `I24` and 25–32 give `I32`. AIFF-C
//! adds `NONE` (big-endian), `sowt` (little-endian) and `fl32`/`FL32` (`F32`);
//! other compression types are `UnsupportedFeature`. The sample rate is an
//! 80-bit extended float and must be a whole number. Channels keep the
//! file's order, as ffmpeg does.

mod decoder;
mod probe;

pub use decoder::AiffDecoder;
pub use probe::AiffProbe;
