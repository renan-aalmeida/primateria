//! AU decoder: the header, then the samples it describes.

use primateria_core::{
    g711, Audio, AudioBuffer, DecodeContext, Decoder, Error, Object, Result, Samples,
};

use crate::{
    be32, ALAW, FLOAT32, FLOAT64, HEADER_LEN, MAGIC, MULAW, PCM16, PCM24, PCM32, PCM8, UNKNOWN_SIZE,
};

/// Decodes AU into `U8`, `I16`, `I24`, `I32` or `F32`; μ-law and A-law into
/// `I16`. A partial frame at the end is dropped.
///
/// Errors: `check_input_len`, and `check_audio_samples` before allocating;
/// `AudioBuffer::new`'s (zero rate or channels); `Corrupt` with `"au: not an
/// AU file"`, `"au: data offset inside the header"`, `"au: data offset past
/// the end"`, `"au: data overruns file"` or `"au: channel count too large"`;
/// `UnsupportedFeature` with `"au: 64-bit float"` or `"au: encoding other
/// than PCM, float or G.711"`.
#[derive(Debug, Default, Clone, Copy)]
pub struct AuDecoder;

impl Decoder for AuDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        if !input.starts_with(MAGIC) || input.len() < HEADER_LEN {
            return Err(Error::Corrupt("au: not an AU file"));
        }
        let offset = be32(input, 4) as usize;
        let size = be32(input, 8);
        let encoding = be32(input, 12);
        let rate = be32(input, 16);
        let channels = u16::try_from(be32(input, 20))
            .map_err(|_| Error::Corrupt("au: channel count too large"))?;
        if offset < HEADER_LEN {
            return Err(Error::Corrupt("au: data offset inside the header"));
        }
        let rest = input
            .get(offset..)
            .ok_or(Error::Corrupt("au: data offset past the end"))?;
        let data = if size == UNKNOWN_SIZE {
            rest
        } else {
            rest.get(..size as usize)
                .ok_or(Error::Corrupt("au: data overruns file"))?
        };
        let bytes = match encoding {
            MULAW | ALAW | PCM8 => 1,
            PCM16 => 2,
            PCM24 => 3,
            PCM32 | FLOAT32 => 4,
            FLOAT64 => return Err(Error::UnsupportedFeature("au: 64-bit float")),
            _ => {
                return Err(Error::UnsupportedFeature(
                    "au: encoding other than PCM, float or G.711",
                ))
            }
        };
        let per_frame = usize::from(channels);
        // Zero channels leave no frames; AudioBuffer::new then names the error.
        let count = data.len().checked_div(per_frame * bytes).unwrap_or(0) * per_frame;
        limits.check_audio_samples(count as u64)?;
        let data = &data[..count * bytes];
        let samples = match encoding {
            MULAW => Samples::I16(data.iter().map(|&b| g711::mulaw_to_i16(b)).collect()),
            ALAW => Samples::I16(data.iter().map(|&b| g711::alaw_to_i16(b)).collect()),
            PCM8 => Samples::U8(data.iter().map(|&b| b ^ 0x80).collect()),
            PCM16 => Samples::I16(
                data.chunks_exact(2)
                    .map(|b| i16::from_be_bytes([b[0], b[1]]))
                    .collect(),
            ),
            PCM24 => Samples::I24(
                data.chunks_exact(3)
                    .map(|b| i32::from_be_bytes([b[0], b[1], b[2], 0]) >> 8)
                    .collect(),
            ),
            PCM32 => Samples::I32(
                data.chunks_exact(4)
                    .map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
                    .collect(),
            ),
            _ => Samples::F32(
                data.chunks_exact(4)
                    .map(|b| f32::from_be_bytes([b[0], b[1], b[2], b[3]]))
                    .collect(),
            ),
        };
        let buffer = AudioBuffer::new(rate, channels, samples)?;
        Ok(Object::Audio(Audio::new(buffer)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use primateria_core::Limits;

    pub(crate) fn au(encoding: u32, channels: u32, size: u32, data: &[u8]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        for v in [32, size, encoding, 8000, channels] {
            out.extend_from_slice(&v.to_be_bytes());
        }
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(data);
        out
    }

    fn decode(input: &[u8]) -> Result<AudioBuffer> {
        let object = AuDecoder.decode(input, &DecodeContext::new(&Limits::default()))?;
        Ok(object.as_audio().expect("audio").buffer.clone())
    }

    #[test]
    fn each_encoding_gives_its_variant() {
        let data = [
            0x80, 0x01, 0x7F, 0xFF, 0x00, 0x00, 0x3F, 0x80, 0x00, 0x00, 0x00, 0x00,
        ];
        let n = UNKNOWN_SIZE;
        assert_eq!(
            decode(&au(PCM8, 1, n, &data[..2])).unwrap().samples,
            Samples::U8(vec![0x00, 0x81])
        );
        assert_eq!(
            decode(&au(PCM16, 1, n, &data)).unwrap().samples,
            Samples::I16(vec![-32767, 32767, 0, 0x3F80, 0, 0])
        );
        assert_eq!(
            decode(&au(PCM24, 2, n, &data)).unwrap().samples,
            Samples::I24(vec![-0x7FFE81, -0x10000, 0x3F8000, 0])
        );
        assert_eq!(
            decode(&au(PCM32, 1, n, &data)).unwrap().samples,
            Samples::I32(vec![-0x7FFE_8001, 0x3F80, 0])
        );
        assert_eq!(
            decode(&au(FLOAT32, 1, 4, &data[6..10])).unwrap().samples,
            Samples::F32(vec![1.0])
        );
        assert_eq!(
            decode(&au(MULAW, 1, 2, &[0x80, 0xFF])).unwrap().samples,
            Samples::I16(vec![32124, 0])
        );
        assert_eq!(
            decode(&au(ALAW, 1, 1, &[0xD5])).unwrap().samples,
            Samples::I16(vec![8])
        );
    }

    #[test]
    fn unknown_size_reads_to_the_end_and_drops_a_partial_frame() {
        let file = au(PCM16, 2, UNKNOWN_SIZE, &[0, 1, 0, 2, 0, 3, 0]);
        let buffer = decode(&file).unwrap();
        assert_eq!(buffer.samples, Samples::I16(vec![1, 2]));
        assert_eq!(buffer.channels, 2);
    }

    #[test]
    fn errors_name_their_cause() {
        let corrupt = |file: &[u8], message| {
            assert!(
                matches!(decode(file), Err(Error::Corrupt(m)) if m == message),
                "{message}: {:?}",
                decode(file)
            );
        };
        corrupt(b".snd", "au: not an AU file");
        corrupt(&au(PCM16, 1, 4, &[0, 0]), "au: data overruns file");
        let mut file = au(PCM16, 1, 0, &[]);
        file[7] = 8;
        corrupt(&file, "au: data offset inside the header");
        file[7] = 200;
        corrupt(&file, "au: data offset past the end");
        file = au(PCM16, 1, 0, &[]);
        file[20] = 1;
        corrupt(&file, "au: channel count too large");
        assert!(matches!(
            decode(&au(FLOAT64, 1, 0, &[])),
            Err(Error::UnsupportedFeature("au: 64-bit float"))
        ));
        assert!(matches!(
            decode(&au(23, 1, 0, &[])),
            Err(Error::UnsupportedFeature(
                "au: encoding other than PCM, float or G.711"
            ))
        ));
        assert!(decode(&au(PCM16, 0, 0, &[])).is_err());
    }
}
