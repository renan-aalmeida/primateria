use primateria_core::{Confidence, Probe};

use crate::decoder::MAGIC;

#[derive(Debug, Default, Clone, Copy)]
pub struct FlacProbe;

impl Probe for FlacProbe {
    /// `Certain` on the `fLaC` marker of native FLAC, else `No`. Ogg FLAC
    /// starts with `OggS` and is not this format.
    fn probe(&self, input: &[u8]) -> Confidence {
        if input.starts_with(MAGIC) {
            Confidence::Certain
        } else {
            Confidence::No
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_certain_only_on_the_marker() {
        assert_eq!(FlacProbe.probe(b"fLaC"), Confidence::Certain);
        assert_eq!(FlacProbe.probe(b"fLaC\0\0\0\x22"), Confidence::Certain);
        for other in [&b""[..], b"fLa", b"FLAC", b"OggS\0\x02", b"RIFF"] {
            assert_eq!(FlacProbe.probe(other), Confidence::No, "{other:?}");
        }
    }
}
