use primateria_core::{Confidence, Probe};

#[derive(Debug, Default, Clone, Copy)]
pub struct GifProbe;

impl Probe for GifProbe {
    /// `Certain` iff the input starts with `GIF87a` or `GIF89a`, else `No`.
    fn probe(&self, input: &[u8]) -> Confidence {
        if input.starts_with(b"GIF87a") || input.starts_with(b"GIF89a") {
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
    fn detects_both_gif_versions() {
        assert_eq!(GifProbe.probe(b"GIF87a"), Confidence::Certain);
        assert_eq!(GifProbe.probe(b"GIF89a\x00\x00"), Confidence::Certain);
    }

    #[test]
    fn rejects_short_input() {
        assert_eq!(GifProbe.probe(&[]), Confidence::No);
        assert_eq!(GifProbe.probe(b"GIF8"), Confidence::No);
        assert_eq!(GifProbe.probe(b"GIF89"), Confidence::No);
    }

    #[test]
    fn rejects_other_signatures() {
        assert_eq!(GifProbe.probe(b"\x89PNG\r\n\x1a\n"), Confidence::No);
        assert_eq!(GifProbe.probe(b"GIF88a"), Confidence::No);
        assert_eq!(GifProbe.probe(b"BM\x00\x00"), Confidence::No);
    }
}
