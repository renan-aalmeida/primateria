use midas_core::{FormatId, Probe};

use crate::header::{BIG_TIFF_MAGIC, CLASSIC_MAGIC};

#[derive(Debug, Default, Clone, Copy)]
pub struct TiffProbe;

impl Probe for TiffProbe {
    /// `Some(FormatId::Tiff)` for `II`/`MM` followed by magic 42 or 43 and at
    /// least four bytes; anything else is `None`.
    fn probe(&self, head: &[u8]) -> Option<FormatId> {
        let order = head.get(0..2)?;
        let magic_bytes: [u8; 2] = head.get(2..4)?.try_into().ok()?;
        let magic = match order {
            b"II" => u16::from_le_bytes(magic_bytes),
            b"MM" => u16::from_be_bytes(magic_bytes),
            _ => return None,
        };
        if magic == CLASSIC_MAGIC || magic == BIG_TIFF_MAGIC {
            Some(FormatId::Tiff)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_little_endian_classic_and_bigtiff() {
        assert_eq!(TiffProbe.probe(b"II*\0"), Some(FormatId::Tiff));
        assert_eq!(TiffProbe.probe(b"II+\0"), Some(FormatId::Tiff));
    }

    #[test]
    fn detects_big_endian_classic_and_bigtiff() {
        assert_eq!(TiffProbe.probe(b"MM\0*"), Some(FormatId::Tiff));
        assert_eq!(TiffProbe.probe(b"MM\0+"), Some(FormatId::Tiff));
    }

    #[test]
    fn rejects_short_or_other_signatures() {
        assert_eq!(TiffProbe.probe(&[]), None);
        assert_eq!(TiffProbe.probe(b"I"), None);
        assert_eq!(TiffProbe.probe(b"II"), None);
        assert_eq!(TiffProbe.probe(b"II*"), None);
        assert_eq!(TiffProbe.probe(b"\x89PNG\r\n\x1a\n"), None);
        assert_eq!(TiffProbe.probe(b"BM\x00\x00"), None);
        assert_eq!(TiffProbe.probe(b"RIFF....WEBP"), None);
        assert_eq!(TiffProbe.probe(b"XX*\0"), None);
    }
}
