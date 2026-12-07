use midas_core::{FormatId, Probe};

#[derive(Debug, Default, Clone, Copy)]
pub struct BmpProbe;

impl Probe for BmpProbe {
    /// `Some(FormatId::Bmp)` iff `head.len() >= 2 && head[0..2] == b"BM"`.
    fn probe(&self, head: &[u8]) -> Option<FormatId> {
        if head.len() >= 2 && &head[0..2] == b"BM" {
            Some(FormatId::Bmp)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_bm_signature() {
        assert_eq!(BmpProbe.probe(b"BM"), Some(FormatId::Bmp));
        assert_eq!(BmpProbe.probe(b"BM\x00\x00\x00\x00"), Some(FormatId::Bmp));
    }

    #[test]
    fn rejects_short_input() {
        assert_eq!(BmpProbe.probe(&[]), None);
        assert_eq!(BmpProbe.probe(b"B"), None);
    }

    #[test]
    fn rejects_other_signatures() {
        assert_eq!(BmpProbe.probe(b"\x89PNG\r\n\x1a\n"), None);
        assert_eq!(BmpProbe.probe(b"RIFF\x24\x00\x00\x00WEBP"), None);
    }
}
