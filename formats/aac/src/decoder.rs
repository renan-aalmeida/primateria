//! A frame's elements, stereo, and the order of the channels.

use primateria_core::{
    tags, Audio, AudioBuffer, DecodeContext, Decoder, Error, Object, Result, Samples,
};

use crate::adts::{frames, FRAME};
use crate::bits::BitReader;
use crate::channel::{Channel, Layout, INTENSITY, INTENSITY_NEGATIVE, NOISE};
use crate::filterbank::{Filterbank, Tail};
use crate::tables::RATES;

/// For 1 to 6 channels, where each one of a frame goes in WAV's order.
const ORDER: [&[usize]; 6] = [
    &[0],
    &[0, 1],
    // Centre, left, right.
    &[2, 0, 1],
    // And the back.
    &[2, 0, 1, 3],
    &[2, 0, 1, 3, 4],
    // And the low frequencies last, which WAV has fourth.
    &[2, 0, 1, 4, 5, 3],
];

/// Decodes AAC-LC in ADTS frames into interleaved `Samples::I16`, rounded and
/// clipped, at the stream's sample rate, with up to 6 channels in WAV's
/// order.
///
/// The tags are those of an ID3v2 tag at the start. What is between frames is
/// skipped. A frame
/// that cannot be decoded is silent rather than dropped. Nothing is cut at
/// the start: an encoder's delay, 1024 samples or more, is not written in
/// ADTS.
///
/// Errors: `UnsupportedFeature` for HE-AAC, other profiles and what else the
/// crate's documentation leaves out; `Corrupt("aac: no frame")`; the first
/// frame's error when none decodes; core's `check_input_len` and
/// `check_audio_samples` (`LimitExceeded`), checked before the output is
/// allocated.
#[derive(Debug, Default, Clone, Copy)]
pub struct AacDecoder;

impl Decoder for AacDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let (header, frames) = frames(input, limits)?;
        if header.profile != 1 {
            return Err(Error::UnsupportedFeature("aac: profile other than LC"));
        }
        let channels = usize::from(header.channels);
        let order = match channels {
            0 => return Err(Error::UnsupportedFeature("aac: channels set by a frame")),
            7 => return Err(Error::UnsupportedFeature("aac: 7.1 channels")),
            n => ORDER[n - 1],
        };
        let mut filterbank = Filterbank::new();
        let mut tails: Vec<Tail> = order.iter().map(|_| Tail::new()).collect();
        let mut random = 0x1F2E_3D4C;
        let mut samples = vec![0i16; frames.len() * FRAME * channels];
        let mut failure = None;
        let mut decoded = false;
        for (frame, out) in frames
            .iter()
            .zip(samples.chunks_exact_mut(FRAME * channels))
        {
            let content = match elements(frame, header.rate, channels, &mut random) {
                Ok(content) => {
                    decoded = true;
                    content
                }
                Err(error) => {
                    failure.get_or_insert(error);
                    Vec::new()
                }
            };
            let silence = Layout::silent(header.rate);
            for (c, tail) in tails.iter_mut().enumerate() {
                match content.get(c) {
                    Some(channel) => filterbank.add(&channel.layout, &channel.spectrum, tail),
                    None => filterbank.add(&silence, &[0.0; FRAME], tail),
                }
                let slots = out[order[c]..].iter_mut().step_by(channels);
                for (slot, v) in slots.zip(tail.take()) {
                    *slot = v.round().clamp(-32768.0, 32767.0) as i16;
                }
            }
        }
        if let (false, Some(error)) = (decoded, failure) {
            return Err(error);
        }
        let buffer = AudioBuffer::new(RATES[header.rate], channels as u16, Samples::I16(samples))?;
        let mut audio = Audio::new(buffer);
        audio.meta.tags = tags::from_id3v2(input);
        Ok(Object::Audio(audio))
    }
}

/// `raw_data_block`: the `count` channels of a frame, ready for the filter
/// bank.
fn elements(frame: &[u8], rate: usize, count: usize, random: &mut u32) -> Result<Vec<Channel>> {
    let mut r = BitReader::new(frame);
    let mut channels = Vec::with_capacity(count);
    loop {
        r.check()?;
        match r.read(3) {
            // One channel, or the one of low frequencies. A tag comes first.
            0 | 3 => {
                r.skip(4);
                channels.push(Channel::parse(&mut r, rate, None, random)?);
            }
            1 => {
                r.skip(4);
                channels.extend(pair(&mut r, rate, random)?);
            }
            2 => return Err(Error::UnsupportedFeature("aac: coupled channel")),
            // Data for others.
            4 => {
                r.skip(4);
                let aligned = r.flag();
                let mut len = r.read(8);
                if len == 255 {
                    len += r.read(8);
                }
                if aligned {
                    r.align();
                }
                r.skip(len * 8);
            }
            5 => return Err(Error::UnsupportedFeature("aac: channels set by a frame")),
            // Filling, or an extension.
            6 => {
                let mut len = r.read(4);
                if len == 15 {
                    len = 14 + r.read(8);
                }
                // 13 and 14: spectral band replication.
                if len > 0 && matches!(r.peek() >> 60, 13 | 14) {
                    return Err(Error::UnsupportedFeature("aac: HE-AAC"));
                }
                r.skip(len * 8);
            }
            _ => break,
        }
        if channels.len() > count {
            return Err(Error::Corrupt("aac: too many channels"));
        }
    }
    r.check()?;
    if channels.len() < count {
        return Err(Error::Corrupt("aac: missing channel"));
    }
    for channel in &mut channels {
        let filters = channel.filters.iter();
        filters.for_each(|filter| filter.apply(&mut channel.spectrum));
    }
    Ok(channels)
}

/// `channel_pair_element`.
fn pair(r: &mut BitReader, rate: usize, random: &mut u32) -> Result<[Channel; 2]> {
    let mut shared = None;
    let mut mask = Vec::new();
    // Whether the mask, for intensity stereo, turns signs.
    let mut turns = false;
    if r.flag() {
        let layout = Layout::parse(r, rate)?;
        let bands = layout.groups.len() * layout.bands;
        mask = match r.read(2) {
            0 => vec![false; bands],
            1 => {
                turns = true;
                (0..bands).map(|_| r.flag()).collect()
            }
            2 => vec![true; bands],
            _ => return Err(Error::Corrupt("aac: stereo mask")),
        };
        shared = Some(layout);
    }
    let mut left = Channel::parse(r, rate, shared.clone(), random)?;
    let mut right = Channel::parse(r, rate, shared, random)?;
    for (i, (group, band)) in right.layout.all_bands().enumerate() {
        // Without a shared layout there is no mask, nor intensity stereo.
        let Some(&masked) = mask.get(i) else {
            break;
        };
        for part in right.layout.parts(group, band) {
            let (l, r) = (&mut left.spectrum[part.clone()], &mut right.spectrum[part]);
            let gain = right.gains[i];
            match (left.books[i], right.books[i]) {
                (_, book @ (INTENSITY | INTENSITY_NEGATIVE)) => {
                    let turned = (book == INTENSITY_NEGATIVE) != (turns && masked);
                    let gain = if turned { -gain } else { gain };
                    r.iter_mut().zip(&*l).for_each(|(r, l)| *r = l * gain);
                }
                // The same noise in both.
                (NOISE, NOISE) if masked => {
                    let gain = gain / left.gains[i];
                    r.iter_mut().zip(&*l).for_each(|(r, l)| *r = l * gain);
                }
                (NOISE, _) | (_, NOISE) => {}
                _ if masked => {
                    for (l, r) in l.iter_mut().zip(r) {
                        (*l, *r) = (*l + *r, *l - *r);
                    }
                }
                _ => {}
            }
        }
    }
    Ok([left, right])
}
