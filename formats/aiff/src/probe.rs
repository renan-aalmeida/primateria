use primateria_core::{Confidence, Probe};

#[derive(Debug, Default, Clone, Copy)]
pub struct AiffProbe;

impl Probe for AiffProbe {
    /// `Certain` for `FORM....AIFF` and `FORM....AIFC`, else `No`.
    fn probe(&self, input: &[u8]) -> Confidence {
        match is_aifc(input) {
            Some(_) => Confidence::Certain,
            None => Confidence::No,
        }
    }
}

/// `Some(false)` for `FORM....AIFF`, `Some(true)` for `FORM....AIFC`.
pub(crate) fn is_aifc(input: &[u8]) -> Option<bool> {
    if input.get(..4)? != b"FORM" {
        return None;
    }
    match input.get(8..12)? {
        b"AIFF" => Some(false),
        b"AIFC" => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_aiff_and_aifc_are_certain_others_no() {
        assert_eq!(AiffProbe.probe(b"FORM\0\0\0\0AIFF"), Confidence::Certain);
        assert_eq!(
            AiffProbe.probe(b"FORM\xff\xff\xff\xffAIFC"),
            Confidence::Certain
        );
        for other in [
            &b""[..],
            b"FORM",
            b"FORM\0\0\0\0AIF",
            b"FORM\0\0\0\0WAVE",
            b"RIFF\0\0\0\0AIFF",
            b"form\0\0\0\0AIFF",
        ] {
            assert_eq!(AiffProbe.probe(other), Confidence::No, "{other:?}");
        }
    }
}
