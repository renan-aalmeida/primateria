//! AAC packets. Another crate decodes AAC, from the ADTS frames of an `.aac`
//! file, so each packet gets the header it would have there.

use primateria_core::{
    Audio, AudioBuffer, DecodeContext, Error, FormatId, Object, Result, Samples,
};

use crate::bits::BitReader;
use crate::container::{cut, Track};

/// Bytes of an ADTS header.
const HEADER: usize = 7;

/// What the edit list plays of an `mp4a` track.
pub(crate) fn decode(track: &Track, ctx: &DecodeContext<'_>) -> Result<Audio> {
    let (rate, channels) = config(settings(track.setup(b"esds")?)?)?;
    let mut stream = Vec::new();
    track.packets(|packet| {
        let len = packet.len() + HEADER;
        if len >= 1 << 13 {
            return Err(Error::Corrupt("mp4: AAC packet too long"));
        }
        // Sync word, no CRC, AAC-LC, and the length; a buffer of no known
        // fullness.
        let header = 0xFFF1 << 40 | 1 << 38 | rate << 34 | channels << 30;
        let header: u64 = header | (len as u64) << 13 | 0x7FF << 2;
        stream.extend_from_slice(&header.to_be_bytes()[1..]);
        stream.extend_from_slice(packet);
        Ok(())
    })?;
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

/// The index of the sample rate and the channels, as ADTS has them, of an
/// `AudioSpecificConfig`.
fn config(settings: &[u8]) -> Result<(u64, u64)> {
    let mut r = BitReader::new(settings);
    match r.read(5)? {
        2 => {}
        5 | 29 => return Err(Error::UnsupportedFeature("aac: HE-AAC")),
        _ => return Err(Error::UnsupportedFeature("aac: profile other than LC")),
    }
    let rate = r.read(4)?;
    if rate > 12 {
        return Err(Error::UnsupportedFeature("aac: unusual sample rate"));
    }
    let channels = r.read(4)?;
    // 1024 samples to a packet, not 960.
    if r.read(1)? == 1 {
        return Err(Error::UnsupportedFeature("aac: 960-sample frames"));
    }
    if channels > 7 {
        return Err(Error::UnsupportedFeature("aac: more than 7.1 channels"));
    }
    Ok((u64::from(rate), u64::from(channels)))
}
