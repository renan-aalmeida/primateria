//! AAC packets. Another crate decodes AAC, from the ADTS frames of an `.aac`
//! file, so each packet gets the header it would have there.

use primateria_core::adts::Adts;
use primateria_core::{
    Audio, AudioBuffer, DecodeContext, Error, FormatId, Object, Result, Samples,
};

use crate::container::{cut, Track};

/// What the edit list plays of an `mp4a` track.
pub(crate) fn decode(track: &Track, ctx: &DecodeContext<'_>) -> Result<Audio> {
    let adts = Adts::new(settings(track.setup(b"esds")?)?)?;
    let mut stream = Vec::new();
    track.packets(|packet| adts.push(packet, &mut stream))?;
    let object = ctx.decode_nested(FormatId::Aac, &stream);
    let audio = match object {
        Ok(Object::Audio(audio)) => audio.buffer,
        // No decoder for it, as when this crate is used on its own.
        Err(Error::UnsupportedFeature("nested image")) | Ok(_) => {
            return Err(Error::UnsupportedFeature("mp4: AAC audio"))
        }
        Err(error) => return Err(error),
    };
    let frames = audio.frames() as u64;
    let Samples::I16(samples) = audio.samples else {
        return Err(Error::UnsupportedFeature("mp4: AAC audio"));
    };
    let played = track.played(frames, audio.sample_rate)?;
    let samples = cut(samples, usize::from(audio.channels), &played, ctx.limits())?;
    let buffer = AudioBuffer::new(audio.sample_rate, audio.channels, Samples::I16(samples))?;
    Ok(Audio::new(buffer))
}

/// The decoder's settings in an `esds` box: descriptors inside each other,
/// each a tag, a length and content.
fn settings(body: &[u8]) -> Result<&[u8]> {
    const BROKEN: Error = Error::Corrupt("mp4: AAC settings");
    let open = |body: &[u8], tag: u8| {
        let mut len = 0;
        let mut at = 1;
        while let Some(&byte) = body.get(at).filter(|_| at < 5) {
            len = len << 7 | usize::from(byte & 0x7F);
            at += 1;
            if byte < 0x80 {
                break;
            }
        }
        let inside = (body.first() == Some(&tag)).then(|| at..at + len);
        inside.ok_or(BROKEN)
    };
    // After a version and flags, the stream: a number, flags, and what they
    // say is there.
    let body = body.get(4..).ok_or(BROKEN)?;
    let body = body.get(open(body, 3)?).ok_or(BROKEN)?;
    let flags = *body.get(2).ok_or(BROKEN)?;
    let mut at = 3;
    at += if flags & 0x80 != 0 { 2 } else { 0 };
    if flags & 0x40 != 0 {
        at += 1 + usize::from(*body.get(at).ok_or(BROKEN)?);
    }
    at += if flags & 0x20 != 0 { 2 } else { 0 };
    let body = body.get(at..).ok_or(BROKEN)?;
    let body = body.get(open(body, 4)?).ok_or(BROKEN)?;
    // MPEG-4 audio, or MPEG-2's AAC-LC.
    if !matches!(body.first(), Some(0x40 | 0x67)) {
        return Err(Error::UnsupportedFeature("mp4: audio codec"));
    }
    let body = body.get(13..).ok_or(BROKEN)?;
    body.get(open(body, 5)?).ok_or(BROKEN)
}
