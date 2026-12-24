use primateria_core::{Confidence, Probe};

use crate::container::EBML;

/// Recognizes WebM and Matroska files.
#[derive(Debug, Default, Clone, Copy)]
pub struct MatroskaProbe;

impl Probe for MatroskaProbe {
    /// `Certain` on an EBML header, which only Matroska and WebM files in use
    /// start with.
    fn probe(&self, input: &[u8]) -> Confidence {
        if input.starts_with(&EBML.to_be_bytes()) {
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
    fn answers_on_the_ebml_header() {
        let webm = b"\x1A\x45\xDF\xA3\x9F\x42\x86\x81\x01";
        assert_eq!(MatroskaProbe.probe(webm), Confidence::Certain);
        assert_eq!(MatroskaProbe.probe(&webm[1..]), Confidence::No);
        assert_eq!(MatroskaProbe.probe(b""), Confidence::No);
    }
}
