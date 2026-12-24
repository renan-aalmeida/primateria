#![deny(unsafe_code)]
//! Primateria WAV (RIFF WAVE) audio format crate.
//!
//! Decoding reads PCM 8/16/24/32-bit and IEEE float 32-bit, from plain
//! `WAVEFORMATEX` or `WAVE_FORMAT_EXTENSIBLE` headers, into the matching
//! `Samples` variant. A-law, μ-law, Microsoft ADPCM and 4-bit IMA ADPCM
//! decode into `I16`, sample for sample as ffmpeg decodes them. 64-bit
//! float, RF64/BW64 and other codecs are `UnsupportedFeature`.
//!
//! Encoding writes each `Samples` variant in its native form and is
//! byte-identical to `ffmpeg -bitexact` (ffmpeg 6.0) for the same samples,
//! header form and channel mask included. The IR keeps no channel layout, so
//! the mask is always ffmpeg's default for the channel count, and the
//! extensible valid-bits field is always the container depth.

mod adpcm;
mod decoder;
mod encoder;
mod info;
mod probe;

pub use decoder::WavDecoder;
pub use encoder::WavEncoder;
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
