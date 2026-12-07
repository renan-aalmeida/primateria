use midas_core::{FormatId, Probe};

#[derive(Debug, Default, Clone, Copy)]
pub struct WebpProbe;

impl Probe for WebpProbe {
    /// `Some(FormatId::Webp)` iff `head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP"`.
    fn probe(&self, head: &[u8]) -> Option<FormatId> {
        if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP" {
            Some(FormatId::Webp)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_riff_webp() {
        let head = b"RIFF\x24\x00\x00\x00WEBP";
        assert_eq!(WebpProbe.probe(head), Some(FormatId::Webp));
    }

    #[test]
    fn rejects_short_input() {
        let long = b"RIFF\x24\x00\x00\x00WEBP";
        assert_eq!(WebpProbe.probe(&long[..11]), None);
        assert_eq!(WebpProbe.probe(b"RIFF\0\0\0\0WEBX"), None);
    }
}
