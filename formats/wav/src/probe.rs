use primateria_core::{Confidence, Probe};

#[derive(Debug, Default, Clone, Copy)]
pub struct WavProbe;

impl Probe for WavProbe {
    /// `Certain` for `RIFF....WAVE`; `No` for anything else, RF64 and BW64
    /// included.
    fn probe(&self, input: &[u8]) -> Confidence {
        if input.starts_with(b"RIFF") && input.get(8..12) == Some(b"WAVE") {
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
    fn riff_wave_is_certain() {
        assert_eq!(WavProbe.probe(b"RIFF\0\0\0\0WAVE"), Confidence::Certain);
        assert_eq!(
            WavProbe.probe(b"RIFF\xff\xff\xff\xffWAVEfmt "),
            Confidence::Certain
        );
    }

    #[test]
    fn other_input_is_no() {
        for input in [
            &b""[..],
            b"RIFF\0\0\0\0WAV",
            b"RIFF\0\0\0\0AVI ",
            b"RF64\xff\xff\xff\xffWAVE",
            b"RIFX\0\0\0\0WAVE",
            b"\x89PNG\r\n\x1a\n",
        ] {
            assert_eq!(WavProbe.probe(input), Confidence::No, "{input:?}");
        }
    }
}
