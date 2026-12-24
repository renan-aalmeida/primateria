#![deny(unsafe_code)]
//! Primateria Matroska format crate: read the sound of WebM, MKV and MKA files,
//! among them what browsers record.
//!
//! The container is Matroska (RFC 9559) in EBML (RFC 8794). Decoding reads the
//! first sound track, and leaves video and every other track alone. Blocks may
//! hold one packet or several, clusters and the segment may have no known size,
//! as in a live recording, and the headers that `mkvmerge` strips from packets
//! are put back.
//!
//! The codecs are other crates', reached through
//! `DecodeContext::decode_nested`, which gets the packets as the file that
//! each one has of its own: Opus, Vorbis, AAC-LC, FLAC, MP3 and PCM. Without a
//! registry that has it, a codec is `UnsupportedFeature("matroska: audio
//! codec")`, as every other one is.
//!
//! There are as many samples as ffmpeg gives: what the file marks as padding
//! at the end is cut, and an encoder's delay at the start is only where the
//! codec's own headers have it, which is Opus.

mod container;
mod decoder;
mod probe;

pub use decoder::MatroskaDecoder;
pub use probe::MatroskaProbe;
