use midas_core::{FormatId, Probe};

#[derive(Debug, Default, Clone, Copy)]
pub struct JpegProbe;

impl Probe for JpegProbe {
    /// `Some(FormatId::Jpeg)` iff `head.len() >= 3 && head[0..3] == [0xFF, 0xD8, 0xFF]`.
    fn probe(&self, head: &[u8]) -> Option<FormatId> {
        if head.len() >= 3 && head[0] == 0xFF && head[1] == 0xD8 && head[2] == 0xFF {
            Some(FormatId::Jpeg)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_start_of_image() {
        assert_eq!(JpegProbe.probe(&[0xFF, 0xD8, 0xFF]), Some(FormatId::Jpeg));
        assert_eq!(
            JpegProbe.probe(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some(FormatId::Jpeg)
        );
    }

    #[test]
    fn rejects_short_input() {
        assert_eq!(JpegProbe.probe(&[]), None);
        assert_eq!(JpegProbe.probe(&[0xFF]), None);
        assert_eq!(JpegProbe.probe(&[0xFF, 0xD8]), None);
    }

    #[test]
    fn rejects_other_signatures() {
        assert_eq!(JpegProbe.probe(b"\x89PNG\r\n\x1a\n"), None);
        assert_eq!(JpegProbe.probe(b"RIFF\x24\x00\x00\x00WEBP"), None);
    }
}
