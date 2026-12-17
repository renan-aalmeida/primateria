use primateria_core::{Confidence, Probe};

use crate::encoder::PNG_SIGNATURE;

#[derive(Debug, Default, Clone, Copy)]
pub struct PngProbe;

impl Probe for PngProbe {
    /// `Certain` iff the input starts with `PNG_SIGNATURE`, else `No`.
    fn probe(&self, input: &[u8]) -> Confidence {
        if input.starts_with(&PNG_SIGNATURE) {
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
    fn detects_png_signature() {
        assert_eq!(PngProbe.probe(&PNG_SIGNATURE), Confidence::Certain);
    }

    #[test]
    fn rejects_short_or_other_input() {
        assert_eq!(PngProbe.probe(&PNG_SIGNATURE[..7]), Confidence::No);
        assert_eq!(PngProbe.probe(b"GIF89a"), Confidence::No);
    }
}
