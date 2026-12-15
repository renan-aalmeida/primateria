#![deny(unsafe_code)]
//! Midas WAV (RIFF WAVE) audio format crate.
//!
//! Decoding reads PCM 8/16/24/32-bit and IEEE float 32-bit, from plain
//! `WAVEFORMATEX` or `WAVE_FORMAT_EXTENSIBLE` headers, into the matching
//! `Samples` variant. 64-bit float, RF64/BW64, A-law, mu-law, ADPCM and other
//! codecs are `UnsupportedFeature`.

mod decoder;
mod probe;

pub use decoder::WavDecoder;
pub use probe::WavProbe;

/// `WAVE_FORMAT_PCM`.
const PCM: u16 = 1;
/// `WAVE_FORMAT_IEEE_FLOAT`.
const FLOAT: u16 = 3;
const EXTENSIBLE: u16 = 0xFFFE;
/// Bytes 4..16 of every `KSDATAFORMAT_SUBTYPE_*` GUID that wraps a format
/// tag; bytes 0..4 hold the tag.
const GUID_TAIL: [u8; 12] = [
    0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];
