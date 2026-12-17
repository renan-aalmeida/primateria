#![deny(unsafe_code)]
//! Primateria AIFF and AIFF-C audio format crate, per Apple's "Audio Interchange
//! File Format" 1.3 and the AIFF-C draft of 1991.
//!
//! Decoding reads integer PCM of 1 to 32 bits. Samples are stored
//! left-justified in whole bytes, so 1–8 bits give `U8` (signed AIFF bytes
//! plus 128), 9–16 give `I16`, 17–24 give `I24` and 25–32 give `I32`. AIFF-C
//! adds `NONE` and `twos` (big-endian), `sowt` (little-endian), `fl32`/`FL32`
//! (`F32`) and `ulaw`/`alaw` (G.711, into `I16`); other compression types are
//! `UnsupportedFeature`. The sample rate is an
//! 80-bit extended float and must be a whole number. Channels keep the
//! file's order, as ffmpeg does.
//!
//! Encoding writes integer samples as plain AIFF big-endian PCM and `F32` as
//! AIFF-C `fl32`, in the chunk layout `ffmpeg -bitexact` writes for one or two
//! channels: `FVER` (AIFF-C only), `COMM`, `SSND` with zero offset and block
//! size. ffmpeg adds a `CHAN` chunk for more than two channels; we have no
//! channel layout to write, so we do not.

mod decoder;
mod encoder;
mod probe;

pub use decoder::AiffDecoder;
pub use encoder::AiffEncoder;
pub use probe::AiffProbe;
