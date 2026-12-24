use primateria_core::adts::Adts;
use primateria_core::{
    ogg, Audio, DecodeContext, Decoder, Error, FormatId, Object, Result, Samples,
};

use crate::container::{unlace, Sound};

/// Decodes the first sound track of a WebM, MKV or MKA file, into the samples
/// that its codec's decoder gives.
///
/// Errors: `UnsupportedFeature` for a codec, compression or encryption that the
/// crate's documentation does not list, and for files one after the other;
/// `Corrupt` for a file without a sound track, or cut short, and for broken
/// elements or blocks; core's `check_input_len` one, for the file and for the
/// packets; the errors of the codec's decoder.
#[derive(Debug, Default, Clone, Copy)]
pub struct MatroskaDecoder;

impl Decoder for MatroskaDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        const OTHER: Error = Error::UnsupportedFeature("matroska: audio codec");
        ctx.limits().check_input_len(input.len())?;
        let sound = Sound::open(input)?;
        let (id, file) = match sound.codec {
            b"A_OPUS" => (FormatId::Opus, opus(&sound)),
            b"A_VORBIS" => (FormatId::Vorbis, vorbis(&sound)?),
            b"A_AAC" => (FormatId::Aac, aac(&sound)?),
            b"A_FLAC" => (
                FormatId::Flac,
                [sound.private, &sound.packets.concat()].concat(),
            ),
            b"A_MPEG/L3" => (FormatId::Mp3, sound.packets.concat()),
            b"A_PCM/INT/LIT" => (FormatId::Wav, wav(&sound, 1, false)?),
            b"A_PCM/INT/BIG" => (FormatId::Wav, wav(&sound, 1, true)?),
            b"A_PCM/FLOAT/IEEE" => (FormatId::Wav, wav(&sound, 3, false)?),
            _ => return Err(OTHER),
        };
        let mut audio = match ctx.decode_nested(id, &file) {
            Ok(Object::Audio(audio)) => audio,
            // No decoder for it, as when this crate is used on its own.
            Err(Error::UnsupportedFeature("nested image")) | Ok(_) => return Err(OTHER),
            Err(error) => return Err(error),
        };
        cut(&mut audio, sound.padding);
        Ok(Object::Audio(audio))
    }
}

/// Cuts the last `padding` nanoseconds.
fn cut(audio: &mut Audio, padding: u64) {
    let buffer = &mut audio.buffer;
    let frames = u128::from(padding) * u128::from(buffer.sample_rate) + 500_000_000;
    let frames = usize::try_from(frames / 1_000_000_000).unwrap_or(usize::MAX);
    let len = buffer.frames().saturating_sub(frames) * usize::from(buffer.channels);
    match &mut buffer.samples {
        Samples::U8(s) => s.truncate(len),
        Samples::I16(s) => s.truncate(len),
        Samples::I24(s) | Samples::I32(s) => s.truncate(len),
        Samples::F32(s) => s.truncate(len),
        _ => {}
    }
}

fn packets<'a>(sound: &'a Sound) -> impl Iterator<Item = &'a [u8]> {
    sound.packets.iter().map(|packet| &**packet)
}

/// An Ogg Opus file. Its second packet is for tags: here a vendor's name of no
/// bytes and no tags.
fn opus(sound: &Sound) -> Vec<u8> {
    let head = [sound.private, b"OpusTags\0\0\0\0\0\0\0\0"];
    ogg::mux(head.into_iter().chain(packets(sound)))
}

/// An Ogg Vorbis file. The track has its three headers in one piece.
fn vorbis(sound: &Sound) -> Result<Vec<u8>> {
    let headers = unlace(sound.private, 1)?;
    Ok(ogg::mux(headers.into_iter().chain(packets(sound))))
}

fn aac(sound: &Sound) -> Result<Vec<u8>> {
    let adts = Adts::new(sound.private)?;
    let mut file = Vec::new();
    for packet in packets(sound) {
        adts.push(packet, &mut file)?;
    }
    Ok(file)
}

/// A WAV file with the format tag `tag`.
fn wav(sound: &Sound, tag: u16, big_endian: bool) -> Result<Vec<u8>> {
    const BAD: Error = Error::Corrupt("matroska: bad PCM settings");
    let mut data = sound.packets.concat();
    let bits = u16::try_from(sound.bits).map_err(|_| BAD)?;
    let channels = u16::try_from(sound.channels).map_err(|_| BAD)?;
    let bytes = usize::from(bits).div_ceil(8);
    let block = u16::try_from(bytes * usize::from(channels)).map_err(|_| BAD)?;
    if block == 0 {
        return Err(BAD);
    }
    if big_endian {
        data.chunks_exact_mut(bytes).for_each(<[u8]>::reverse);
    }
    let len = u32::try_from(data.len()).map_err(|_| Error::LimitExceeded("input bytes"))?;
    let rate = sound.rate.round() as u32;
    let mut file = b"RIFF\xFF\xFF\xFF\xFFWAVEfmt \x10\0\0\0".to_vec();
    file.extend(tag.to_le_bytes());
    file.extend(channels.to_le_bytes());
    file.extend(rate.to_le_bytes());
    file.extend(rate.wrapping_mul(block.into()).to_le_bytes());
    file.extend(block.to_le_bytes());
    file.extend(bits.to_le_bytes());
    file.extend(b"data");
    file.extend(len.to_le_bytes());
    file.append(&mut data);
    Ok(file)
}
