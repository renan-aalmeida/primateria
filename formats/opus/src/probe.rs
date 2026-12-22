use primateria_core::{Confidence, Probe};

#[derive(Debug, Default, Clone, Copy)]
pub struct OpusProbe;

impl Probe for OpusProbe {
    /// `Certain` when the input starts with an Ogg page whose first packet
    /// begins with `OpusHead`; `No` otherwise, which covers the other codecs
    /// in Ogg.
    fn probe(&self, input: &[u8]) -> Confidence {
        let segments = input.get(26).map_or(0, |&n| usize::from(n));
        let body = 27 + segments;
        if input.starts_with(b"OggS") && input.get(body..body + 8) == Some(b"OpusHead") {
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
    fn answers_on_the_first_packet() {
        let page = |packet: &[u8]| [b"OggS", &[0; 22][..], &[1, 9], packet].concat();
        let opus = page(b"OpusHead\x01");
        assert_eq!(OpusProbe.probe(&opus), Confidence::Certain);
        assert_eq!(OpusProbe.probe(&opus[..opus.len() - 2]), Confidence::No);
        assert_eq!(OpusProbe.probe(&page(b"\x01vorbis\0")), Confidence::No);
        assert_eq!(OpusProbe.probe(b"OpusHead"), Confidence::No);
        assert_eq!(OpusProbe.probe(b""), Confidence::No);
    }
}
