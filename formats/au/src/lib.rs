#![deny(unsafe_code)]
//! Primateria AU format crate: Sun/NeXT `.au`/`.snd` audio, a 24-byte
//! big-endian header (magic `.snd`, data offset, data size, encoding, sample
//! rate, channels), an optional annotation and interleaved big-endian samples.
//!
//! Decoding reads encodings 1 (μ-law) and 27 (A-law) into `I16`, 2–5 (8 to
//! 32-bit PCM) into `U8`/`I16`/`I24`/`I32` and 6 (32-bit float) into `F32`.
//! A data size of `0xFFFFFFFF` means "to the end of the file". 64-bit float
//! and the G.72x ADPCM encodings are `UnsupportedFeature`.
//!
//! Encoding writes each `Samples` variant as its PCM or float encoding, with
//! a 32-byte header (8 zero bytes of annotation), as ffmpeg and Python's
//! `sunau` do.

mod decoder;
mod encoder;

pub use decoder::AuDecoder;
pub use encoder::AuEncoder;

use primateria_core::{Confidence, Probe};

const MAGIC: &[u8; 4] = b".snd";
const HEADER_LEN: usize = 24;
const UNKNOWN_SIZE: u32 = u32::MAX;

const MULAW: u32 = 1;
const PCM8: u32 = 2;
const PCM16: u32 = 3;
const PCM24: u32 = 4;
const PCM32: u32 = 5;
const FLOAT32: u32 = 6;
const FLOAT64: u32 = 7;
const ALAW: u32 = 27;

fn be32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// Detects AU by its magic.
#[derive(Debug, Default, Clone, Copy)]
pub struct AuProbe;

impl Probe for AuProbe {
    /// `Certain` for `.snd` with a whole header whose data offset is at least
    /// 24 and whose rate and channels are non-zero; `Weak` for `.snd` with any
    /// other header; `No` without `.snd`.
    fn probe(&self, input: &[u8]) -> Confidence {
        if !input.starts_with(MAGIC) {
            return Confidence::No;
        }
        match input.get(..HEADER_LEN) {
            Some(h) if be32(h, 4) >= 24 && be32(h, 16) != 0 && be32(h, 20) != 0 => {
                Confidence::Certain
            }
            _ => Confidence::Weak,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_needs_magic_and_a_sane_header() {
        let mut header = MAGIC.to_vec();
        for v in [24, 0, PCM16, 8000, 1] {
            header.extend_from_slice(&u32::to_be_bytes(v));
        }
        assert_eq!(AuProbe.probe(&header), Confidence::Certain);
        assert_eq!(AuProbe.probe(&header[..10]), Confidence::Weak);
        header[23] = 0;
        assert_eq!(AuProbe.probe(&header), Confidence::Weak);
        assert_eq!(AuProbe.probe(b"RIFF"), Confidence::No);
    }
}
