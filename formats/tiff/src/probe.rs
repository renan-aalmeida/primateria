use primateria_core::{Confidence, Probe};

use crate::header::{BIG_TIFF_MAGIC, CLASSIC_MAGIC};

#[derive(Debug, Default, Clone, Copy)]
pub struct TiffProbe;

impl Probe for TiffProbe {
    /// `Certain` for `II`/`MM` followed by magic 42 or 43; anything else is `No`.
    fn probe(&self, input: &[u8]) -> Confidence {
        let magic = match (input.get(0..2), input.get(2..4)) {
            (Some(b"II"), Some(&[low, high])) => u16::from_le_bytes([low, high]),
            (Some(b"MM"), Some(&[high, low])) => u16::from_be_bytes([high, low]),
            _ => return Confidence::No,
        };
        if magic == CLASSIC_MAGIC || magic == BIG_TIFF_MAGIC {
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
    fn detects_little_endian_classic_and_bigtiff() {
        assert_eq!(TiffProbe.probe(b"II*\0"), Confidence::Certain);
        assert_eq!(TiffProbe.probe(b"II+\0"), Confidence::Certain);
    }

    #[test]
    fn detects_big_endian_classic_and_bigtiff() {
        assert_eq!(TiffProbe.probe(b"MM\0*"), Confidence::Certain);
        assert_eq!(TiffProbe.probe(b"MM\0+"), Confidence::Certain);
    }

    #[test]
    fn rejects_short_or_other_signatures() {
        assert_eq!(TiffProbe.probe(&[]), Confidence::No);
        assert_eq!(TiffProbe.probe(b"I"), Confidence::No);
        assert_eq!(TiffProbe.probe(b"II"), Confidence::No);
        assert_eq!(TiffProbe.probe(b"II*"), Confidence::No);
        assert_eq!(TiffProbe.probe(b"\x89PNG\r\n\x1a\n"), Confidence::No);
        assert_eq!(TiffProbe.probe(b"BM\x00\x00"), Confidence::No);
        assert_eq!(TiffProbe.probe(b"RIFF....WEBP"), Confidence::No);
        assert_eq!(TiffProbe.probe(b"XX*\0"), Confidence::No);
    }
}
