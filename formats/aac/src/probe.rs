use primateria_core::{Confidence, Probe};

use crate::adts::{tag_len, Header};

/// Detects AAC in ADTS frames.
#[derive(Debug, Default, Clone, Copy)]
pub struct AacProbe;

impl Probe for AacProbe {
    /// `Certain` for two ADTS headers of the same stream one frame apart, at
    /// the start or after an ID3v2 tag; `Weak` for a single one; `No`
    /// otherwise.
    fn probe(&self, input: &[u8]) -> Confidence {
        let data = input.get(tag_len(input)..).unwrap_or_default();
        let Some(first) = Header::parse(data) else {
            return Confidence::No;
        };
        match data.get(first.len..).and_then(Header::parse) {
            Some(second) if second.same_stream(&first) => Confidence::Certain,
            _ => Confidence::Weak,
        }
    }
}
