use primateria_core::{Confidence, Probe};

#[derive(Debug, Default, Clone, Copy)]
pub struct JpegProbe;

impl Probe for JpegProbe {
    /// `Certain` iff the input starts with `FF D8 FF`, else `No`.
    fn probe(&self, input: &[u8]) -> Confidence {
        if input.starts_with(&[0xFF, 0xD8, 0xFF]) {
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
    fn detects_start_of_image() {
        assert_eq!(JpegProbe.probe(&[0xFF, 0xD8, 0xFF]), Confidence::Certain);
        assert_eq!(
            JpegProbe.probe(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Confidence::Certain
        );
    }

    #[test]
    fn rejects_short_input() {
        assert_eq!(JpegProbe.probe(&[]), Confidence::No);
        assert_eq!(JpegProbe.probe(&[0xFF]), Confidence::No);
        assert_eq!(JpegProbe.probe(&[0xFF, 0xD8]), Confidence::No);
    }

    #[test]
    fn rejects_other_signatures() {
        assert_eq!(JpegProbe.probe(b"\x89PNG\r\n\x1a\n"), Confidence::No);
        assert_eq!(JpegProbe.probe(b"RIFF\x24\x00\x00\x00WEBP"), Confidence::No);
    }
}
