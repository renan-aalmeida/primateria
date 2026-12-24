//! The MP3 decoder: tags, frames, gapless trim and 16-bit output.

use primateria_core::{
    tags, Audio, AudioBuffer, DecodeContext, Decoder, Error, Limits, Object, Result, Samples,
};

use crate::layer3::Layer3;
use crate::stream;
use crate::tags::{audio_end, audio_start, vbr_info, Trim};

/// Decodes MPEG-1, MPEG-2 and MPEG-2.5 Layer III into interleaved
/// `Samples::I16`, rounded half away from zero and clipped, at the stream's
/// sample rate and channel count (1, or 2 for stereo, joint and dual).
///
/// The tags are those of the first ID3v2 tag at the start, or else of the
/// ID3v1 tag at the end; other ID3v2 tags and APEv2 ones are skipped, junk between frames is skipped by resynchronising, a Xing/Info/VBRI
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
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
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
        let mut audio = Audio::new(buffer);
        audio.meta.tags = tags::from_id3v2(input);
        if let (true, Some(last)) = (audio.meta.tags.is_empty(), input.last_chunk()) {
            audio.meta.tags = tags::from_id3v1(last);
        }
        Ok(Object::Audio(audio))
    }
}

/// Scales by 32768, rounds half away from zero and clips; NaN gives 0.
/// Truncates and tests the exact fraction: `round()` is a libm call on x86-64
/// without SSE4.1. Clamping first is the same as clamping the rounded value.
fn to_i16(x: f32) -> i16 {
    let y = (x * 32768.0).clamp(-32768.0, 32767.0);
    let t = y as i32;
    let frac = y - t as f32; // exact for |y| <= 32768; NaN stays NaN and t is 0
    (t + i32::from(frac >= 0.5) - i32::from(frac <= -0.5)) as i16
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

    #[test]
    fn matches_round_on_edges_and_a_dense_sweep() {
        let old = |x: f32| (x * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
        let tiny = f32::from_bits(1);
        let edges = [
            f32::NAN,
            -f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.0,
            -0.0,
            tiny,
            -tiny,
        ];
        let edges = edges
            .into_iter()
            .chain([f32::MAX, f32::MIN, f32::MIN_POSITIVE, 1e10, -1e10]);
        // Every multiple of 1/64 in [-40000, 40000] after scaling, so every .5, and its neighbours.
        let sweep = (-40000 * 64..=40000 * 64).map(|k| k as f32 / 64.0 / 32768.0);
        let sweep = sweep.flat_map(|x| [x, x.next_up(), x.next_down()]);
        for x in edges.chain(sweep) {
            assert_eq!(to_i16(x), old(x), "{x:e}");
        }
    }
}
