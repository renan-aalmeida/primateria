//! The MP3 decoder: tags, frames, gapless trim and 16-bit output.

use midas_core::{
    Audio, AudioBuffer, DecodeContext, Decoder, Error, Limits, Object, Result, Samples,
};

use crate::layer3::Layer3;
use crate::stream;
use crate::tags::{audio_end, audio_start, vbr_info, Trim};

/// Decodes MPEG-1, MPEG-2 and MPEG-2.5 Layer III into interleaved
/// `Samples::I16`, rounded half away from zero and clipped, at the stream's
/// sample rate and channel count (1, or 2 for stereo, joint and dual).
///
/// ID3v2 tags at the start and APEv2/ID3v1 tags at the end are skipped,
/// junk between frames is skipped by resynchronising, a Xing/Info/VBRI
/// header frame is not decoded, and a LAME tag's delay and padding are
/// trimmed the way ffmpeg trims them (see `tags::Trim`), so the output has
/// as many samples as `ffmpeg -i x.mp3 -f s16le`. Frames that cannot be
/// decoded are silent rather than dropped.
///
/// Errors: core's `check_input_len` one; `Corrupt("mp3: no Layer III
/// frame")` when no frame is found and `Corrupt("mp3: no decodable frame")`
/// when none decodes; the `stream::frames` `UnsupportedFeature`s (Layer
/// I/II, free format, a sample rate or channel count change); and
/// `LimitExceeded("audio samples")`, checked before the output is
/// allocated.
#[derive(Debug, Default, Clone, Copy)]
pub struct Mp3Decoder;

impl Decoder for Mp3Decoder {
    fn decode(&self, input: &[u8], ctx: &DecodeContext<'_>) -> Result<Object> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let start = audio_start(input);
        let data = &input[..audio_end(input, start)];
        // The frame list may exceed the limit by what the trim removes (a
        // tag frame and up to 2 * 4095 + 529 samples per channel); this only
        // bounds its size, the exact check comes below.
        let slack = Limits {
            max_audio_samples: limits.max_audio_samples.saturating_add(2 * 3 * 4096),
            ..*limits
        };
        let frames = stream::frames(data, start, &slack)?;
        let first = frames
            .first()
            .ok_or(Error::Corrupt("mp3: no Layer III frame"))?;
        let header = first.header;
        let info = vbr_info(&data[first.pos..], &header);
        let audio = if info.is_tag {
            &frames[1..]
        } else {
            &frames[..]
        };
        let spf = header.samples();
        let channels = header.channels();

        let mut trim = Trim::new(&info, spf);
        let kept: usize = (0..audio.len()).map(|k| trim.frame(k).1).sum();
        limits.check_audio_samples((kept * channels) as u64)?;
        let mut samples = Vec::with_capacity(kept * channels);
        let mut layer3 = Layer3::default();
        let mut pcm = vec![0.0f32; spf * channels];
        let mut trim = Trim::new(&info, spf);
        let mut decoded = false;
        for (k, frame) in audio.iter().enumerate() {
            decoded |= layer3.decode(&data[frame.pos..frame.end], &frame.header, &mut pcm);
            let (offset, count) = trim.frame(k);
            let kept = &pcm[offset * channels..(offset + count) * channels];
            samples.extend(kept.iter().map(|&x| to_i16(x)));
        }
        if !decoded {
            return Err(Error::Corrupt("mp3: no decodable frame"));
        }
        let buffer =
            AudioBuffer::new(header.sample_rate(), channels as u16, Samples::I16(samples))?;
        Ok(Object::Audio(Audio::new(buffer)))
    }
}

/// Scales by 32768, rounds half away from zero and clips; NaN gives 0.
fn to_i16(x: f32) -> i16 {
    (x * 32768.0).round().clamp(-32768.0, 32767.0) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_rounding_half_away_and_clipping() {
        assert_eq!(to_i16(0.5 / 32768.0), 1);
        assert_eq!(to_i16(-0.5 / 32768.0), -1);
        assert_eq!(to_i16(0.49 / 32768.0), 0);
        assert_eq!(to_i16(1.0), 32767);
        assert_eq!(to_i16(-1.5), -32768);
        assert_eq!(to_i16(f32::NAN), 0);
    }
}
