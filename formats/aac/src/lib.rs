#![deny(unsafe_code)]
//! Primateria AAC format crate: decode AAC-LC (ISO/IEC 14496-3 and 13818-7),
//! the sound of most `.m4a` and `.mp4` files, here as the ADTS frames of an
//! `.aac` file. `primateria-format-mp4` hands it the packets of its files.
//!
//! Every tool of AAC-LC is there: long and short windows, mid/side and
//! intensity stereo, noise substitution, pulses and temporal noise shaping,
//! with up to 5.1 channels.
//!
//! `UnsupportedFeature`: HE-AAC (spectral band replication, and parametric
//! stereo on top of it), the Main, SSR and LTP profiles, 7.1 channels,
//! coupled channels, and frames of more than one block.

mod adts;
mod bits;
mod channel;
mod decoder;
mod filterbank;
mod huffman;
mod probe;
mod tables;
mod tns;

pub use decoder::AacDecoder;
pub use probe::AacProbe;
