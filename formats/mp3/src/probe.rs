use primateria_core::{Confidence, Probe};

use crate::header::{parse, Header};
use crate::tags::id3v2_len;

#[derive(Debug, Default, Clone, Copy)]
pub struct Mp3Probe;

/// A Layer III header with no reserved field (emphasis included) and a
/// known bitrate.
fn layer3(bytes: &[u8]) -> Option<Header> {
    let h = parse(bytes)?;
    (h.layer == 3 && h.bitrate_index != 0 && h.emphasis != 2).then_some(h)
}

impl Probe for Mp3Probe {
    /// `Certain` for an ID3v2 tag followed by a Layer III header, or for two
    /// Layer III headers of the same stream one frame apart at the start;
    /// `Weak` for a single Layer III header at the start; `No` otherwise
    /// (Layer I/II and free-format headers included).
    fn probe(&self, input: &[u8]) -> Confidence {
        if let Some(len) = id3v2_len(input) {
            return match input.get(len..).and_then(layer3) {
                Some(_) => Confidence::Certain,
                None => Confidence::No,
            };
        }
        let Some(first) = layer3(input) else {
            return Confidence::No;
        };
        let second = first
            .frame_len()
            .and_then(|len| input.get(len..))
            .and_then(layer3);
        match second {
            Some(h) if h.same_stream(&first) => Confidence::Certain,
            _ => Confidence::Weak,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(header: [u8; 4], count: usize) -> Vec<u8> {
        let mut frame = header.to_vec();
        frame.resize(parse(&header).unwrap().frame_len().unwrap(), 0);
        frame.repeat(count)
    }

    const L3: [u8; 4] = [0xFF, 0xFB, 0x90, 0x64];

    #[test]
    fn two_frames_or_a_tag_and_a_frame_are_certain() {
        assert_eq!(Mp3Probe.probe(&frames(L3, 2)), Confidence::Certain);
        let mut tagged = b"ID3\x03\x00\x00\x00\x00\x00\x04abcd".to_vec();
        tagged.extend_from_slice(&L3);
        assert_eq!(Mp3Probe.probe(&tagged), Confidence::Certain);
        tagged[14] = 0;
        assert_eq!(Mp3Probe.probe(&tagged), Confidence::No);
    }

    #[test]
    fn one_frame_is_weak() {
        assert_eq!(Mp3Probe.probe(&L3), Confidence::Weak);
        assert_eq!(Mp3Probe.probe(&frames(L3, 1)), Confidence::Weak);
        // The next header of another stream (48 kHz) does not count.
        let mut mixed = frames(L3, 1);
        mixed.extend_from_slice(&[0xFF, 0xFB, 0x94, 0x64]);
        assert_eq!(Mp3Probe.probe(&mixed), Confidence::Weak);
    }

    #[test]
    fn other_headers_are_no() {
        assert_eq!(Mp3Probe.probe(&[]), Confidence::No);
        assert_eq!(
            Mp3Probe.probe(&frames([0xFF, 0xFD, 0x90, 0x00], 2)),
            Confidence::No
        );
        assert_eq!(
            Mp3Probe.probe(&[0xFF, 0xFB, 0x00, 0x64]),
            Confidence::No,
            "free format"
        );
        assert_eq!(
            Mp3Probe.probe(&[0xFF, 0xFB, 0x90, 0x66]),
            Confidence::No,
            "emphasis 2"
        );
        assert_eq!(Mp3Probe.probe(b"\xFF\xD8\xFF\xE0"), Confidence::No, "JPEG");
    }
}
