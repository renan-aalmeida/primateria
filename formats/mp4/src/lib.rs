#![deny(unsafe_code)]
//! Primateria MP4 format crate: decode and encode the sound of M4A, MP4 and
//! QuickTime files: Apple Lossless (ALAC) both ways, and AAC decode.
//!
//! The container is the ISO base media file format (ISO/IEC 14496-12) and its
//! ancestor QuickTime. Decoding reads the first sound track, and leaves video
//! and every other track alone. The edit list is followed: it cuts the start
//! and the end, and its gaps are left out. An end less than one tick of the
//! movie's clock before the last sample is that clock's rounding, not a cut.
//! Other codecs are `UnsupportedFeature`.
//!
//! AAC is another crate's, reached through `DecodeContext::decode_nested`:
//! without a registry that has it, it is `UnsupportedFeature("mp4: AAC audio")`.
//!
//! ALAC is as Apple's reference decoder reads it
//! (<https://github.com/macosforge/alac>): 16, 20, 24 and 32 bits, 1 to 8
//! channels, which come out in WAV's order.
//!
//! Encoding writes an M4A of 4096-sample packets with the `moov` box first,
//! so a player can start before it has the whole file.

mod aac;
mod alac;
mod alac_encoder;
mod bits;
mod container;
mod decoder;
mod encoder;
mod probe;
mod tags;

pub use decoder::M4aDecoder;
pub use encoder::M4aEncoder;
pub use probe::M4aProbe;
