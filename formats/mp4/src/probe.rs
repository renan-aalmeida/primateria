use primateria_core::{Confidence, Probe};

/// The brands of the image formats that share the container: HEIC, AVIF and
/// what they have in common.
const IMAGES: [&[u8]; 10] = [
    b"mif1", b"mif2", b"msf1", b"heic", b"heix", b"heim", b"heis", b"hevc", b"avif", b"avis",
];

#[derive(Debug, Default, Clone, Copy)]
pub struct M4aProbe;

impl Probe for M4aProbe {
    /// `Certain` on an `ftyp` box first, unless its brand is an image's.
    /// `Weak` on another box that QuickTime files from before `ftyp` start
    /// with.
    fn probe(&self, input: &[u8]) -> Confidence {
        match (input.get(4..8), input.get(8..12)) {
            (Some(b"ftyp"), Some(brand)) if !IMAGES.contains(&brand) => Confidence::Certain,
            (Some(b"moov" | b"mdat" | b"wide" | b"skip" | b"free"), Some(_)) => Confidence::Weak,
            _ => Confidence::No,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_on_the_first_box() {
        let cases = [
            (&b"\0\0\0\x1cftypM4A \0\0\x02\0"[..], Confidence::Certain),
            (b"\0\0\0\x20ftypisom\0\0\x02\0", Confidence::Certain),
            (b"\0\0\0\x14ftypqt  \0\0\x02\0", Confidence::Certain),
            (b"\0\0\0\x18ftypheic\0\0\0\0", Confidence::No),
            (b"\0\0\0\x18ftypavif\0\0\0\0", Confidence::No),
            (b"\0\0\0\x08wide\0\0\0\x08", Confidence::Weak),
            (b"\0\0\0\x1cftyp", Confidence::No),
            (b"RIFF\0\0\0\0WAVEfmt ", Confidence::No),
            (b"", Confidence::No),
        ];
        for (input, expected) in cases {
            assert_eq!(M4aProbe.probe(input), expected, "{input:?}");
        }
    }
}
