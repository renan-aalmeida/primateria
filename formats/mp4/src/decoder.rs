use primateria_core::{
    Audio, AudioBuffer, DecodeContext, Decoder, Error, Limits, Object, Result, Samples,
};

use crate::aac;
use crate::alac::{AlacDecoder, Config};
use crate::container::{cut, Track};
use crate::tags;

/// Decodes the first sound track of an MP4, M4A or QuickTime file.
///
/// ALAC of 16 bits gives `I16`, 20 (left-justified) and 24 `I24`, and 32
/// `I32`.
///
/// Errors: `UnsupportedFeature` for another codec, a fragmented file and
/// what else the crate's documentation leaves out; `Corrupt` for a file
/// without a sound track, boxes, packets or tables that are cut short, and
/// packets that break ALAC's rules; core's `check_input_len` and
/// `check_audio_samples` (`LimitExceeded`), and `AudioBuffer::new`'s.
#[derive(Debug, Default, Clone, Copy)]
pub struct M4aDecoder;

impl Decoder for M4aDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let track = Track::open(input)?;
        match &track.codec {
            b"alac" => {}
            b"mp4a" => {
                let mut audio = aac::decode(&track, ctx)?;
                audio.meta.tags = tags::read(input);
                return Ok(Object::Audio(audio));
            }
            b"enca" | b"drms" => return Err(Error::UnsupportedFeature("mp4: encrypted audio")),
            _ => return Err(Error::UnsupportedFeature("mp4: audio codec")),
        }
        // A version and flags come before ALAC's settings.
        let setup = track.setup(b"alac")?;
        let config = Config::parse(setup.get(4..).unwrap_or_default())?;
        let (rate, channels) = (config.rate, config.channels as u16);
        let samples = match config.bits {
            16 => Samples::I16(decode(&track, config, limits, |v| v as i16)?),
            20 => Samples::I24(decode(&track, config, limits, |v| v << 4)?),
            24 => Samples::I24(decode(&track, config, limits, |v| v)?),
            _ => Samples::I32(decode(&track, config, limits, |v| v)?),
        };
        let buffer = AudioBuffer::new(rate, channels, samples)?;
        let mut audio = Audio::new(buffer);
        audio.meta.tags = tags::read(input);
        Ok(Object::Audio(audio))
    }
}

/// What the edit list plays of the track, interleaved.
fn decode<T: Copy + Default>(
    track: &Track,
    config: Config,
    limits: &Limits,
    convert: impl Fn(i32) -> T,
) -> Result<Vec<T>> {
    let (rate, channels) = (config.rate, config.channels);
    let mut alac = AlacDecoder::new(config);
    let mut out: Vec<T> = Vec::new();
    track.packets(|packet| {
        let frames = alac.decode(packet)?;
        let start = out.len();
        let len = start + frames * channels;
        limits.check_audio_samples(len as u64)?;
        out.resize(len, T::default());
        for (c, samples) in alac.channels.iter().enumerate() {
            let slots = out[start + c..].iter_mut().step_by(channels);
            slots.zip(samples).for_each(|(slot, &v)| *slot = convert(v));
        }
        Ok(())
    })?;
    let played = track.played((out.len() / channels) as u64, rate)?;
    cut(out, channels, &played, limits)
}
