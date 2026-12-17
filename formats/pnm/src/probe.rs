use primateria_core::{Confidence, Probe};

use crate::header::{magic, parse_header};

#[derive(Debug, Default, Clone, Copy)]
pub struct PnmProbe;

impl Probe for PnmProbe {
    /// `Certain` when the whole header parses with values the decoder accepts;
    /// `Weak` when only `P1`-`P7` and a whitespace byte match; else `No`.
    fn probe(&self, input: &[u8]) -> Confidence {
        if parse_header(input).is_ok() {
            Confidence::Certain
        } else if magic(input).is_some() {
            Confidence::Weak
        } else {
            Confidence::No
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_valid_header_is_certain() {
        for input in [
            &b"P1\n2 2\n"[..],
            b"P2 2 2 15\n",
            b"P3 2 2 100\n",
            b"P4\n# comment\n2 2\n",
            b"P5 2 2 65535\n",
            b"P6\n2 2\n255\n\x00\x01",
            b"P7\nWIDTH 2\nHEIGHT 2\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n",
        ] {
            assert_eq!(PnmProbe.probe(input), Confidence::Certain, "{input:?}");
        }
    }

    #[test]
    fn magic_and_whitespace_alone_are_weak() {
        for input in [
            &b"P6 "[..],
            b"P1\n",
            b"P6\n2 2\n",
            b"P6\n2 2\n0\n",
            b"P6\n2 2\n65536\n",
            b"P6\n0 2\n255\n",
            b"P6\n2 2\n255",
            b"P2 1 1 99999999999999999999\n",
            b"P7\nWIDTH 2\nHEIGHT 2\nDEPTH 4\nMAXVAL 255\nTUPLTYPE CMYK\nENDHDR\n",
            b"P7\nWIDTH 2\n",
            b"P3 is a parking zone\n",
        ] {
            assert_eq!(PnmProbe.probe(input), Confidence::Weak, "{input:?}");
        }
    }

    #[test]
    fn anything_else_is_no() {
        for input in [
            &b""[..],
            b"P",
            b"P6",
            b"P6x",
            b"P0 1 1 255\n",
            b"P8 1 1 255\n",
            b"p6 1 1 255\n",
            b" P6 1 1 255\n",
            b"\x89PNG\r\n\x1a\n",
            b"BM",
        ] {
            assert_eq!(PnmProbe.probe(input), Confidence::No, "{input:?}");
        }
    }
}
