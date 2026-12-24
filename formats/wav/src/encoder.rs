//! WAV encoder: the header ffmpeg 6.0's `wav` muxer writes with `-bitexact`.

use primateria_core::{EncodeOptions, Encoder, Error, Object, Result, Samples};

use crate::{info, EXTENSIBLE, FLOAT, GUID_TAIL, PCM};

#[derive(Debug, Default, Clone, Copy)]
pub struct WavEncoder;

impl Encoder for WavEncoder {
    /// Writes each `Samples` variant in its native form: `U8` as 8-bit PCM,
    /// `I16`/`I24`/`I32` as 16/24/32-bit PCM, `F32` as IEEE float with a
    /// `fact` chunk. Chunks are `fmt `, the tags that have a place in `INFO`
    /// (`LIST`, when there are any), `fact` (float only) and `data`, with
    /// the pad byte after odd data. The header is `WAVE_FORMAT_EXTENSIBLE`
    /// when ffmpeg's is: above 16 bits, above 48 kHz, or above 2 channels
    /// with an ffmpeg default layout; else a 16-byte `PCMWAVEFORMAT`.
    ///
    /// `ClassMismatch` for a non-audio `Object`; `Corrupt("wav: invalid audio
    /// buffer")` for a zero rate or channel count or a partial frame, and
    /// `Corrupt("audio: 24-bit sample out of range")` (the public fields can
    /// bypass `AudioBuffer::new`); `WouldLoseData` with `"wav: block align
    /// over 65535"`, `"wav: byte rate over 4 GiB/s"` or `"wav: file over 4
    /// GiB"` when a header field can't hold the value.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let audio = obj.audio()?;
        let buffer = &audio.buffer;
        let (rate, channels, samples) = (buffer.sample_rate, buffer.channels, &buffer.samples);
        if rate == 0 || channels == 0 || samples.len() % usize::from(channels) != 0 {
            return Err(Error::Corrupt("wav: invalid audio buffer"));
        }
        let bits = samples.bits();
        let float = matches!(samples, Samples::F32(_));
        let block_align = u16::try_from(u32::from(channels) * u32::from(bits / 8))
            .map_err(|_| Error::WouldLoseData("wav: block align over 65535"))?;
        let byte_rate = rate
            .checked_mul(u32::from(block_align))
            .ok_or(Error::WouldLoseData("wav: byte rate over 4 GiB/s"))?;
        let mask = channel_mask(channels);
        let extensible = (channels > 2 && mask.is_some()) || bits > 16 || rate > 48_000;
        let fmt_len = if extensible { 40 } else { 16 };
        let fact_len = if float { 12 } else { 0 };
        let data_len = samples.len() * usize::from(bits / 8);
        let info = info::write(&audio.meta.tags);
        let chunks = 8 + fmt_len + info.len() + fact_len + 8 + data_len + (data_len & 1);
        let riff_size =
            u32::try_from(4 + chunks).map_err(|_| Error::WouldLoseData("wav: file over 4 GiB"))?;
        let tag = if float { FLOAT } else { PCM };

        let mut out = Vec::with_capacity(riff_size as usize + 8);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_size.to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&(fmt_len as u32).to_le_bytes());
        out.extend_from_slice(&(if extensible { EXTENSIBLE } else { tag }).to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&bits.to_le_bytes());
        if extensible {
            out.extend_from_slice(&22u16.to_le_bytes());
            out.extend_from_slice(&bits.to_le_bytes()); // valid bits
            out.extend_from_slice(&mask.unwrap_or(0).to_le_bytes());
            out.extend_from_slice(&u32::from(tag).to_le_bytes());
            out.extend_from_slice(&GUID_TAIL);
        }
        out.extend_from_slice(&info);
        if float {
            out.extend_from_slice(b"fact\x04\0\0\0");
            let frames = samples.len() / usize::from(channels);
            out.extend_from_slice(&(frames as u32).to_le_bytes());
        }
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data_len as u32).to_le_bytes());
        match samples {
            Samples::U8(s) => out.extend_from_slice(s),
            Samples::I16(s) => out.extend(s.iter().flat_map(|v| v.to_le_bytes())),
            Samples::I24(s) => {
                if s.iter().any(|v| !(-(1 << 23)..1 << 23).contains(v)) {
                    return Err(Error::Corrupt("audio: 24-bit sample out of range"));
                }
                out.extend(s.iter().flat_map(|v| {
                    let [a, b, c, _] = v.to_le_bytes();
                    [a, b, c]
                }));
            }
            Samples::I32(s) => out.extend(s.iter().flat_map(|v| v.to_le_bytes())),
            Samples::F32(s) => out.extend(s.iter().flat_map(|v| v.to_le_bytes())),
            _ => return Err(Error::UnsupportedFeature("wav: sample format")),
        }
        if data_len % 2 == 1 {
            out.push(0);
        }
        Ok(out)
    }
}

/// The channel mask ffmpeg 6.0 writes for its default layout of each channel
/// count (`av_channel_layout_default`), measured with `-ac 1..=32`: `None`
/// for counts without a default layout, `Some(0)` for the 16- and
/// 24-channel layouts, whose channels go past the 18 WAV mask bits.
fn channel_mask(channels: u16) -> Option<u32> {
    match channels {
        1 => Some(0x4),   // FC
        2 => Some(0x3),   // FL FR
        3 => Some(0xB),   // 2.1: FL FR LFE
        4 => Some(0x107), // 4.0: FL FR FC BC
        5 => Some(0x37),  // 5.0(back)
        6 => Some(0x3F),  // 5.1(back)
        7 => Some(0x70F), // 6.1
        8 => Some(0x63F), // 7.1
        16 | 24 => Some(0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use primateria_core::{
        Audio, AudioBuffer, Class, DecodeContext, Decoder, Image, ImageBuffer, Limits, Value,
    };

    use crate::WavDecoder;

    fn encode(rate: u32, channels: u16, samples: Samples) -> Result<Vec<u8>> {
        let buffer = AudioBuffer::new(rate, channels, samples).unwrap();
        WavEncoder.encode(
            &Object::Audio(Audio::new(buffer)),
            &EncodeOptions::default(),
        )
    }

    fn le16(bytes: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([bytes[at], bytes[at + 1]])
    }

    #[test]
    fn every_variant_round_trips() {
        let cases = [
            Samples::U8(vec![0, 128, 255]),
            Samples::I16(vec![i16::MIN, -1, 0, i16::MAX]),
            Samples::I24(vec![-(1 << 23), -1, 0, (1 << 23) - 1]),
            Samples::I32(vec![i32::MIN, -1, 0, i32::MAX]),
            Samples::F32(vec![-1.0, -0.0, f32::MIN_POSITIVE, f32::INFINITY]),
        ];
        for samples in cases {
            let wav = encode(44_100, 1, samples.clone()).unwrap();
            let object = WavDecoder
                .decode(&wav, &DecodeContext::new(&Limits::default()))
                .unwrap();
            let back = &object.audio().unwrap().buffer;
            assert_eq!((back.sample_rate, back.channels), (44_100, 1));
            assert_eq!(back.samples, samples);
        }
    }

    #[test]
    fn header_form_follows_ffmpeg() {
        // (rate, channels, samples) → fmt tag
        let tag = |rate, channels, samples| le16(&encode(rate, channels, samples).unwrap(), 20);
        assert_eq!(tag(48_000, 2, Samples::I16(vec![0; 2])), PCM);
        assert_eq!(tag(48_000, 1, Samples::U8(vec![0])), PCM);
        assert_eq!(tag(48_001, 2, Samples::I16(vec![0; 2])), EXTENSIBLE);
        assert_eq!(tag(8_000, 3, Samples::U8(vec![0; 3])), EXTENSIBLE);
        assert_eq!(tag(8_000, 9, Samples::I16(vec![0; 9])), PCM);
        assert_eq!(tag(8_000, 16, Samples::I16(vec![0; 16])), EXTENSIBLE);
        assert_eq!(tag(8_000, 1, Samples::I24(vec![0])), EXTENSIBLE);
        assert_eq!(tag(8_000, 9, Samples::I32(vec![0; 9])), EXTENSIBLE);
    }

    #[test]
    fn non_audio_is_class_mismatch() {
        let image = Object::Image(Image::new(ImageBuffer::rgba8(1, 1, vec![0; 4]).unwrap()));
        let cases = [
            (image, Class::Image),
            (Object::Data(Value::Null), Class::Data),
        ];
        for (object, class) in cases {
            match WavEncoder.encode(&object, &EncodeOptions::default()) {
                Err(Error::ClassMismatch { from, to }) => {
                    assert_eq!((from, to), (class, Class::Audio));
                }
                other => panic!("{class}: {other:?}"),
            }
        }
    }

    #[test]
    fn inconsistent_buffers_are_rejected_without_panicking() {
        let raw = |rate, channels, samples| {
            let buffer = AudioBuffer {
                sample_rate: rate,
                channels,
                samples,
            };
            WavEncoder.encode(
                &Object::Audio(Audio::new(buffer)),
                &EncodeOptions::default(),
            )
        };
        for (rate, channels, samples) in [
            (0, 1, Samples::U8(vec![0])),
            (8_000, 0, Samples::U8(vec![0])),
            (8_000, 2, Samples::U8(vec![0])),
        ] {
            assert!(matches!(
                raw(rate, channels, samples),
                Err(Error::Corrupt("wav: invalid audio buffer"))
            ));
        }
        assert!(matches!(
            raw(8_000, 1, Samples::I24(vec![1 << 23])),
            Err(Error::Corrupt("audio: 24-bit sample out of range"))
        ));
    }

    #[test]
    fn header_fields_that_overflow_would_lose_data() {
        assert!(matches!(
            encode(8_000, 16_384, Samples::I32(vec![0; 16_384])),
            Err(Error::WouldLoseData("wav: block align over 65535"))
        ));
        assert!(matches!(
            encode(u32::MAX, 1, Samples::I16(vec![0])),
            Err(Error::WouldLoseData("wav: byte rate over 4 GiB/s"))
        ));
    }
}
