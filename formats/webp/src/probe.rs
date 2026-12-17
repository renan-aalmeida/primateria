use primateria_core::{Confidence, Probe};

#[derive(Debug, Default, Clone, Copy)]
pub struct WebpProbe;

impl Probe for WebpProbe {
    /// `Certain` iff `input[0..4] == b"RIFF"` and `input[8..12] == b"WEBP"`, else `No`.
    fn probe(&self, input: &[u8]) -> Confidence {
        if input.starts_with(b"RIFF") && input.get(8..12) == Some(b"WEBP") {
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
    fn detects_riff_webp() {
        let head = b"RIFF\x24\x00\x00\x00WEBP";
        assert_eq!(WebpProbe.probe(head), Confidence::Certain);
    }

    #[test]
    fn rejects_short_input() {
        let long = b"RIFF\x24\x00\x00\x00WEBP";
        assert_eq!(WebpProbe.probe(&long[..11]), Confidence::No);
        assert_eq!(WebpProbe.probe(b"RIFF\0\0\0\0WEBX"), Confidence::No);
    }
}
