//! AIFF encoder: integers as plain AIFF PCM, `F32` as AIFF-C `fl32`.

use primateria_core::{tags, EncodeOptions, Encoder, Error, Limits, Object, Result, Samples};

/// FVER timestamp of AIFF-C Version 1 (May 23, 1990, 2:40 pm).
const AIFC_VERSION_1: u32 = 0xA280_5140;

#[derive(Debug, Default, Clone, Copy)]
pub struct AiffEncoder;

impl Encoder for AiffEncoder {
    /// `U8` is written as signed 8-bit (minus 128), `I16`/`I24`/`I32` as 16-,
    /// 24- and 32-bit big-endian PCM, `F32` as AIFF-C `fl32`, in ffmpeg's
    /// chunk layout, then the tags in an `ID3 ` chunk. Without tags, the output
    /// is the same bytes as `ffmpeg -bitexact` for one or two channels.
    ///
    /// Errors: `ClassMismatch` for a non-audio `Object`; the
    /// `check_audio_samples` error of `Limits::default()`, so every file
    /// written is one our decoder opens with default limits (and far below
    /// AIFF's 4 GiB); the `Corrupt` errors of `AudioBuffer::new` for a buffer
    /// that breaks its invariants (its fields are public).
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let audio = obj.audio()?;
        let buffer = &audio.buffer;
        let samples = &buffer.samples;
        let channels = usize::from(buffer.channels);
        if buffer.sample_rate == 0 {
            return Err(Error::Corrupt("audio: zero sample rate"));
        }
        if channels == 0 {
            return Err(Error::Corrupt("audio: zero channels"));
        }
        if samples.len() % channels != 0 {
            return Err(Error::Corrupt("audio: samples not a multiple of channels"));
        }
        Limits::default().check_audio_samples(samples.len() as u64)?;
        // At most 2^28 samples of 4 bytes: every size below fits a u32.
        let frames = (samples.len() / channels) as u32;
        let bits = samples.bits();
        let data_len = samples.len() as u32 * u32::from(bits / 8);
        let aifc = matches!(samples, Samples::F32(_));
        let comm_len: u32 = if aifc { 24 } else { 18 };
        let fver_len: u32 = if aifc { 12 } else { 0 };
        let pad = data_len & 1;
        // Under 2^28 bytes.
        let mut id3 = tags::to_id3v2(&audio.meta.tags);
        let id3_len = id3.len() as u32;
        if id3_len % 2 == 1 {
            id3.push(0);
        }
        let id3_chunk = if id3.is_empty() {
            0
        } else {
            8 + id3.len() as u32
        };
        let form_len = 4 + fver_len + 8 + comm_len + 16 + data_len + pad + id3_chunk;

        let mut out = Vec::with_capacity(8 + form_len as usize);
        out.extend_from_slice(b"FORM");
        out.extend_from_slice(&form_len.to_be_bytes());
        if aifc {
            out.extend_from_slice(b"AIFCFVER");
            out.extend_from_slice(&4u32.to_be_bytes());
            out.extend_from_slice(&AIFC_VERSION_1.to_be_bytes());
        } else {
            out.extend_from_slice(b"AIFF");
        }
        out.extend_from_slice(b"COMM");
        out.extend_from_slice(&comm_len.to_be_bytes());
        out.extend_from_slice(&buffer.channels.to_be_bytes());
        out.extend_from_slice(&frames.to_be_bytes());
        out.extend_from_slice(&bits.to_be_bytes());
        out.extend_from_slice(&extended(buffer.sample_rate));
        if aifc {
            // Compression type, then an empty compression name and its pad byte.
            out.extend_from_slice(b"fl32\0\0");
        }
        out.extend_from_slice(b"SSND");
        out.extend_from_slice(&(8 + data_len).to_be_bytes());
        // Offset and block size.
        out.extend_from_slice(&[0; 8]);
        match samples {
            Samples::U8(values) => out.extend(values.iter().map(|v| v ^ 0x80)),
            Samples::I16(values) => values
                .iter()
                .for_each(|v| out.extend_from_slice(&v.to_be_bytes())),
            Samples::I24(values) => {
                for v in values {
                    if !(-(1 << 23)..1 << 23).contains(v) {
                        return Err(Error::Corrupt("audio: 24-bit sample out of range"));
                    }
                    out.extend_from_slice(&v.to_be_bytes()[1..]);
                }
            }
            Samples::I32(values) => values
                .iter()
                .for_each(|v| out.extend_from_slice(&v.to_be_bytes())),
            Samples::F32(values) => values
                .iter()
                .for_each(|v| out.extend_from_slice(&v.to_bits().to_be_bytes())),
            _ => return Err(Error::UnsupportedFeature("aiff: sample format")),
        }
        if pad == 1 {
            out.push(0);
        }
        if !id3.is_empty() {
            out.extend_from_slice(b"ID3 ");
            out.extend_from_slice(&id3_len.to_be_bytes());
            out.extend_from_slice(&id3);
        }
        Ok(out)
    }
}

/// `rate` (non-zero) as an 80-bit IEEE 754 extended float.
fn extended(rate: u32) -> [u8; 10] {
    let zeros = u64::from(rate).leading_zeros();
    let exponent = (16_383 + 63 - zeros) as u16;
    let mut bytes = [0; 10];
    bytes[..2].copy_from_slice(&exponent.to_be_bytes());
    bytes[2..].copy_from_slice(&(u64::from(rate) << zeros).to_be_bytes());
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use primateria_core::{Audio, AudioBuffer};

    #[test]
    fn extended_matches_the_standard_encodings() {
        assert_eq!(extended(44_100), *b"\x40\x0e\xac\x44\0\0\0\0\0\0");
        assert_eq!(extended(8_000), *b"\x40\x0b\xfa\0\0\0\0\0\0\0");
        assert_eq!(extended(1), *b"\x3f\xff\x80\0\0\0\0\0\0\0");
        assert_eq!(extended(u32::MAX), *b"\x40\x1e\xff\xff\xff\xff\0\0\0\0");
    }

    fn encode(buffer: AudioBuffer) -> Result<Vec<u8>> {
        AiffEncoder.encode(
            &Object::Audio(Audio::new(buffer)),
            &EncodeOptions::default(),
        )
    }

    #[test]
    fn buffers_breaking_the_invariants_are_corrupt() {
        let raw = |rate, channels, samples| AudioBuffer {
            sample_rate: rate,
            channels,
            samples,
        };
        let cases = [
            (raw(0, 1, Samples::U8(vec![])), "audio: zero sample rate"),
            (raw(8_000, 0, Samples::U8(vec![])), "audio: zero channels"),
            (
                raw(8_000, 2, Samples::I16(vec![0; 3])),
                "audio: samples not a multiple of channels",
            ),
            (
                raw(8_000, 1, Samples::I24(vec![1 << 23])),
                "audio: 24-bit sample out of range",
            ),
        ];
        for (buffer, message) in cases {
            let err = encode(buffer).unwrap_err().to_string();
            assert_eq!(err, format!("corrupt data: {message}"));
        }
    }

    #[test]
    fn too_many_samples_exceed_the_default_limit() {
        // Empty-length check only: the limit is checked before writing.
        let buffer = AudioBuffer::new(8_000, 1, Samples::U8(vec![0; (1 << 28) + 1])).unwrap();
        assert!(matches!(
            encode(buffer),
            Err(Error::LimitExceeded("audio samples"))
        ));
    }
}
