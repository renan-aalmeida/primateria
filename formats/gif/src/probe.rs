use midas_core::{FormatId, Probe};

#[derive(Debug, Default, Clone, Copy)]
pub struct GifProbe;

impl Probe for GifProbe {
    /// `Some(FormatId::Gif)` iff `head.len() >= 6` and the first six bytes are
    /// `GIF87a` or `GIF89a`.
    fn probe(&self, head: &[u8]) -> Option<FormatId> {
        if head.len() >= 6 && (&head[0..6] == b"GIF87a" || &head[0..6] == b"GIF89a") {
            Some(FormatId::Gif)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_both_gif_versions() {
        assert_eq!(GifProbe.probe(b"GIF87a"), Some(FormatId::Gif));
        assert_eq!(GifProbe.probe(b"GIF89a\x00\x00"), Some(FormatId::Gif));
    }

    #[test]
    fn rejects_short_input() {
        assert_eq!(GifProbe.probe(&[]), None);
        assert_eq!(GifProbe.probe(b"GIF8"), None);
        assert_eq!(GifProbe.probe(b"GIF89"), None);
    }

    #[test]
    fn rejects_other_signatures() {
        assert_eq!(GifProbe.probe(b"\x89PNG\r\n\x1a\n"), None);
        assert_eq!(GifProbe.probe(b"GIF88a"), None);
        assert_eq!(GifProbe.probe(b"BM\x00\x00"), None);
    }
}
