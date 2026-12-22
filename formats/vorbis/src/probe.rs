use primateria_core::{Confidence, Probe};

#[derive(Debug, Default, Clone, Copy)]
pub struct VorbisProbe;

impl Probe for VorbisProbe {
    /// `Certain` when the input starts with an Ogg page whose first packet
    /// begins with the Vorbis identification signature `\x01vorbis`; `No`
    /// otherwise, which covers Ogg Opus, FLAC and Theora. The page CRC is the
    /// decoder's to check.
    fn probe(&self, input: &[u8]) -> Confidence {
        let segments = input.get(26).map_or(0, |&n| usize::from(n));
        let body = 27 + segments;
        if input.starts_with(b"OggS") && input.get(body..body + 7) == Some(b"\x01vorbis") {
            Confidence::Certain
        } else {
            Confidence::No
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The start of a file whose first page holds `packet`.
    fn page(packet: &[u8]) -> Vec<u8> {
        [b"OggS", &[0; 22][..], &[1, packet.len() as u8], packet].concat()
    }

    #[test]
    fn answers_on_the_first_packet() {
        let vorbis = page(b"\x01vorbis\0\0\0\0");
        assert_eq!(VorbisProbe.probe(&vorbis), Confidence::Certain);
        assert_eq!(
            VorbisProbe.probe(&vorbis[..vorbis.len() - 4]),
            Confidence::Certain
        );
        assert_eq!(
            VorbisProbe.probe(&vorbis[..vorbis.len() - 5]),
            Confidence::No
        );
        let opus = page(b"OpusHead\x01\x02");
        assert_eq!(VorbisProbe.probe(&opus), Confidence::No);
        let setup_first = page(b"\x05vorbis");
        assert_eq!(VorbisProbe.probe(&setup_first), Confidence::No);
        assert_eq!(VorbisProbe.probe(b"OggS"), Confidence::No);
        assert_eq!(VorbisProbe.probe(b""), Confidence::No);
        assert_eq!(VorbisProbe.probe(b"RIFF\0\0\0\0WAVE"), Confidence::No);
    }
}
