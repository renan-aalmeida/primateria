use primateria_core::{Confidence, Probe};

use crate::header::{HeaderKind, FILE_HEADER_LEN};

#[derive(Debug, Default, Clone, Copy)]
pub struct BmpProbe;

impl Probe for BmpProbe {
    /// Two bytes of `BM` are weak evidence: `Certain` only when the DIB header
    /// size that follows the file header is one the decoder accepts, else `Weak`.
    /// `No` without `BM`.
    fn probe(&self, input: &[u8]) -> Confidence {
        if !input.starts_with(b"BM") {
            return Confidence::No;
        }
        let dib_size = input
            .get(FILE_HEADER_LEN..FILE_HEADER_LEN + 4)
            .and_then(|bytes| bytes.try_into().ok())
            .map(u32::from_le_bytes);
        match dib_size.map(HeaderKind::from_size) {
            Some(Ok(_)) => Confidence::Certain,
            _ => Confidence::Weak,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `BM`, 12 file-header bytes, then a DIB header size field.
    fn with_dib_size(size: u32) -> Vec<u8> {
        let mut bytes = b"BM".to_vec();
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(&size.to_le_bytes());
        bytes
    }

    #[test]
    fn accepted_dib_header_size_is_certain() {
        for size in [12, 40, 52, 56, 108, 124] {
            assert_eq!(
                BmpProbe.probe(&with_dib_size(size)),
                Confidence::Certain,
                "size {size}"
            );
        }
    }

    #[test]
    fn bm_alone_or_with_an_unaccepted_header_size_is_weak() {
        assert_eq!(BmpProbe.probe(b"BM"), Confidence::Weak);
        assert_eq!(BmpProbe.probe(b"BM\x00\x00\x00\x00"), Confidence::Weak);
        assert_eq!(BmpProbe.probe(&with_dib_size(13)), Confidence::Weak);
        // OS/2 v2 decodes to UnsupportedFeature, so it is not accepted.
        assert_eq!(BmpProbe.probe(&with_dib_size(64)), Confidence::Weak);
    }

    #[test]
    fn rejects_short_input() {
        assert_eq!(BmpProbe.probe(&[]), Confidence::No);
        assert_eq!(BmpProbe.probe(b"B"), Confidence::No);
    }

    #[test]
    fn rejects_other_signatures() {
        assert_eq!(BmpProbe.probe(b"\x89PNG\r\n\x1a\n"), Confidence::No);
        assert_eq!(BmpProbe.probe(b"RIFF\x24\x00\x00\x00WEBP"), Confidence::No);
    }
}
