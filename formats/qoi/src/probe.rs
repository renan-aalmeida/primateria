use primateria_core::{Confidence, Probe};

use crate::header::{parse_header, MAGIC};

#[derive(Debug, Default, Clone, Copy)]
pub struct QoiProbe;

impl Probe for QoiProbe {
    /// `Certain` for `qoif` with a full 14-byte header whose channels are 3 or
    /// 4, colorspace 0 or 1 and dimensions non-zero; `Weak` for `qoif` with any
    /// other header; `No` without `qoif`.
    fn probe(&self, input: &[u8]) -> Confidence {
        if !input.starts_with(MAGIC) {
            return Confidence::No;
        }
        match parse_header(input) {
            Ok(header) if header.width != 0 && header.height != 0 => Confidence::Certain,
            _ => Confidence::Weak,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(width: u32, height: u32, channels: u8, colorspace: u8) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[channels, colorspace]);
        bytes
    }

    #[test]
    fn valid_header_is_certain() {
        for (channels, colorspace) in [(3, 0), (3, 1), (4, 0), (4, 1)] {
            assert_eq!(
                QoiProbe.probe(&header(1, 1, channels, colorspace)),
                Confidence::Certain
            );
        }
        // The probe looks at the header only: huge dimensions are the decoder's call.
        assert_eq!(
            QoiProbe.probe(&header(u32::MAX, u32::MAX, 4, 0)),
            Confidence::Certain
        );
    }

    #[test]
    fn magic_with_a_bad_header_is_weak() {
        assert_eq!(QoiProbe.probe(b"qoif"), Confidence::Weak);
        assert_eq!(QoiProbe.probe(&header(1, 1, 4, 0)[..13]), Confidence::Weak);
        assert_eq!(QoiProbe.probe(&header(0, 1, 4, 0)), Confidence::Weak);
        assert_eq!(QoiProbe.probe(&header(1, 0, 4, 0)), Confidence::Weak);
        assert_eq!(QoiProbe.probe(&header(1, 1, 1, 0)), Confidence::Weak);
        assert_eq!(QoiProbe.probe(&header(1, 1, 4, 2)), Confidence::Weak);
    }

    #[test]
    fn other_input_is_no() {
        assert_eq!(QoiProbe.probe(&[]), Confidence::No);
        assert_eq!(QoiProbe.probe(b"qoi"), Confidence::No);
        assert_eq!(
            QoiProbe.probe(b"QOIF\0\0\0\x01\0\0\0\x01\x04\0"),
            Confidence::No
        );
        assert_eq!(QoiProbe.probe(b"\x89PNG\r\n\x1a\n"), Confidence::No);
    }
}
