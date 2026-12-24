use primateria_core::{Confidence, Probe};

/// The brands of AVIF images, and of animated ones, which have a still one too.
const BRANDS: [&[u8]; 2] = [b"avif", b"avis"];

#[derive(Debug, Default, Clone, Copy)]
pub struct AvifProbe;

impl Probe for AvifProbe {
    /// `Certain` on an `ftyp` box first that has a brand of AVIF images,
    /// whether the major one or one that the file is compatible with.
    fn probe(&self, input: &[u8]) -> Confidence {
        let Some((len, rest)) = input.split_first_chunk::<4>() else {
            return Confidence::No;
        };
        let len = u32::from_be_bytes(*len) as usize;
        let body = &rest[..rest.len().min(len.saturating_sub(4))];
        // After the major brand comes a version, which is not a brand.
        let mut words = body.chunks_exact(4).enumerate();
        let is_ftyp = words.next().is_some_and(|(_, word)| word == b"ftyp");
        if is_ftyp && words.any(|(at, word)| at != 2 && BRANDS.contains(&word)) {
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
    fn answers_on_the_brands() {
        let cases = [
            (
                &b"\0\0\0\x18ftypavif\0\0\0\0mif1avif"[..],
                Confidence::Certain,
            ),
            (b"\0\0\0\x18ftypmif1\0\0\0\0mif1avif", Confidence::Certain),
            (b"\0\0\0\x14ftypavis\0\0\0\0", Confidence::Certain),
            (b"\0\0\0\x18ftypmif1\0\0\0\0mif1heic", Confidence::No),
            (b"\0\0\0\x14ftypheic\0\0\0\0mif1avif", Confidence::No),
            (b"\0\0\0\x14ftypmif1avifmif1", Confidence::No),
            (b"\0\0\0\x18ftypisom\0\0\x02\0isommp41", Confidence::No),
            (b"\0\0\0\x18ftyp", Confidence::No),
            (b"\0\0\0\x01ftypavif", Confidence::No),
            (b"", Confidence::No),
        ];
        for (input, expected) in cases {
            assert_eq!(AvifProbe.probe(input), expected, "{input:?}");
        }
    }
}
