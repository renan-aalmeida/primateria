use midas_core::{FormatId, Probe};

use crate::encoder::PNG_SIGNATURE;

#[derive(Debug, Default, Clone, Copy)]
pub struct PngProbe;

impl Probe for PngProbe {
    /// `Some(FormatId::Png)` iff `head` starts with `PNG_SIGNATURE`.
    fn probe(&self, head: &[u8]) -> Option<FormatId> {
        if head.starts_with(&PNG_SIGNATURE) {
            Some(FormatId::Png)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_png_signature() {
        assert_eq!(PngProbe.probe(&PNG_SIGNATURE), Some(FormatId::Png));
    }

    #[test]
    fn rejects_short_or_other_input() {
        assert_eq!(PngProbe.probe(&PNG_SIGNATURE[..7]), None);
        assert_eq!(PngProbe.probe(b"GIF89a"), None);
    }
}
