//! AU encoder: a 32-byte header, then big-endian samples.

use primateria_core::{EncodeOptions, Encoder, Error, Object, Result, Samples};

use crate::{FLOAT32, MAGIC, PCM16, PCM24, PCM32, PCM8};

/// Header plus 8 zero bytes of annotation, as ffmpeg and Python's `sunau` write.
const DATA_OFFSET: u32 = 32;

/// Encodes `U8` as 8-bit signed PCM, `I16`/`I24`/`I32` as 16/24/32-bit PCM and
/// `F32` as 32-bit float, all big-endian, with the exact data size.
///
/// Errors: `ClassMismatch` for a non-audio object; `UnsupportedFeature("au:
/// sample format")` for a sample type added later; `LimitExceeded("au: data
/// larger than 4 GiB")` when the size does not fit the header.
#[derive(Debug, Default, Clone, Copy)]
pub struct AuEncoder;

impl Encoder for AuEncoder {
    fn encode(&self, obj: &Object<'_>, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let buffer = &obj.audio()?.buffer;
        let (encoding, data): (u32, Vec<u8>) = match &buffer.samples {
            Samples::U8(v) => (PCM8, v.iter().map(|&b| b ^ 0x80).collect()),
            Samples::I16(v) => (PCM16, v.iter().flat_map(|s| s.to_be_bytes()).collect()),
            Samples::I24(v) => (
                PCM24,
                v.iter()
                    .flat_map(|s| s.to_be_bytes()[1..].to_vec())
                    .collect(),
            ),
            Samples::I32(v) => (PCM32, v.iter().flat_map(|s| s.to_be_bytes()).collect()),
            Samples::F32(v) => (FLOAT32, v.iter().flat_map(|s| s.to_be_bytes()).collect()),
            _ => return Err(Error::UnsupportedFeature("au: sample format")),
        };
        // u32::MAX itself means "unknown size", so it is out too.
        let size = u32::try_from(data.len())
            .ok()
            .filter(|&n| n != u32::MAX)
            .ok_or(Error::LimitExceeded("au: data larger than 4 GiB"))?;
        let mut out = Vec::with_capacity(DATA_OFFSET as usize + data.len());
        out.extend_from_slice(MAGIC);
        for v in [
            DATA_OFFSET,
            size,
            encoding,
            buffer.sample_rate,
            u32::from(buffer.channels),
        ] {
            out.extend_from_slice(&v.to_be_bytes());
        }
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(&data);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AuDecoder;
    use primateria_core::{Audio, AudioBuffer, DecodeContext, Decoder, Limits};

    #[test]
    fn every_sample_type_round_trips() {
        for samples in [
            Samples::U8(vec![0, 128, 255, 1]),
            Samples::I16(vec![i16::MIN, -1, 0, i16::MAX]),
            Samples::I24(vec![-(1 << 23), -1, 0, (1 << 23) - 1]),
            Samples::I32(vec![i32::MIN, -1, 0, i32::MAX]),
            Samples::F32(vec![-1.0, 0.5, 0.0, 1.0]),
        ] {
            let audio = Audio::new(AudioBuffer::new(44100, 2, samples.clone()).unwrap());
            let bytes = AuEncoder
                .encode(&Object::Audio(audio), &EncodeOptions::default())
                .unwrap();
            assert_eq!(&bytes[..4], b".snd");
            assert_eq!(
                bytes.len(),
                32 + samples.len() * usize::from(samples.bits() / 8)
            );
            let back = AuDecoder
                .decode(&bytes, &DecodeContext::new(&Limits::default()))
                .unwrap();
            let buffer = &back.as_audio().unwrap().buffer;
            assert_eq!((buffer.sample_rate, buffer.channels), (44100, 2));
            assert_eq!(buffer.samples, samples);
        }
    }
}
