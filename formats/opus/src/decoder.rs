//! From an Ogg Opus file (RFC 7845) to samples: its headers, its frames in
//! SILK, CELT or both, the passage from one to the other, and which samples
//! to keep.

use std::ops::Range;

use primateria_core::ogg::{demux, Packet, Stream};
use primateria_core::{
    tags, Audio, AudioBuffer, DecodeContext, Decoder, Error, Limits, Object, Result, Samples,
};

use crate::celt::Celt;
use crate::packet::{frames, Frames, Kind, Mode};
use crate::range::RangeDecoder;
use crate::silk::Silk;

/// Decodes the first stream of an Ogg Opus file into interleaved
/// `Samples::I16` at 48 kHz, the rate that Opus plays at, whatever rate the
/// sound had before.
///
/// Errors: core's `check_input_len` and `check_audio_samples` ones, checked
/// before the output is allocated; the errors of core's `ogg::demux`;
/// `UnsupportedFeature("opus: more than 2 channels")`;
/// `UnsupportedFeature("opus: channel mapping")`; `Corrupt("opus: bad
/// header")`; `Corrupt("opus: bad packet")`.
#[derive(Debug, Default, Clone, Copy)]
pub struct OpusDecoder;

impl Decoder for OpusDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let stream = demux(input)?;
        let mut audio = Audio::new(decode_stream(&stream, limits)?);
        let comment = stream
            .packets
            .get(1)
            .and_then(|p| p.data.get(b"OpusTags".len()..));
        audio.meta.tags = tags::from_vorbis(comment.unwrap_or_default());
        Ok(Object::Audio(audio))
    }
}

/// The identification header (RFC 7845, section 5.1).
struct Head {
    channels: usize,
    /// Samples to drop at the start.
    skip: usize,
    gain: f32,
}

fn head(packet: &[u8]) -> Result<Head> {
    const BAD: Error = Error::Corrupt("opus: bad header");
    let fields = packet.strip_prefix(b"OpusHead").ok_or(BAD)?;
    let &[version, channels, skip_low, skip_high, _, _, _, _, gain_low, gain_high, family, ..] =
        fields
    else {
        return Err(BAD);
    };
    if version >= 16 || channels == 0 {
        return Err(BAD);
    }
    if channels > 2 {
        return Err(Error::UnsupportedFeature("opus: more than 2 channels"));
    }
    if family != 0 {
        return Err(Error::UnsupportedFeature("opus: channel mapping"));
    }
    let decibels = f32::from(i16::from_le_bytes([gain_low, gain_high])) / 256.0;
    Ok(Head {
        channels: channels.into(),
        skip: u16::from_le_bytes([skip_low, skip_high]).into(),
        gain: 10f32.powf(decibels / 20.0),
    })
}

fn decode_stream(stream: &Stream, limits: &Limits) -> Result<AudioBuffer> {
    let packet = |i: usize| stream.packets.get(i).map_or(&[][..], |p| p.data.as_slice());
    let head = head(packet(0))?;
    if !packet(1).starts_with(b"OpusTags") {
        return Err(Error::Corrupt("opus: bad header"));
    }
    let packets = stream.packets.get(2..).unwrap_or_default();
    let audio = packets
        .iter()
        .map(|p| Ok((p, frames(&p.data)?)))
        .collect::<Result<Vec<_>>>()?;
    let kept = kept(stream, &audio, head.skip);
    limits.check_audio_samples((kept.len() * head.channels) as u64)?;
    let mut out = Vec::with_capacity(kept.len() * head.channels);
    let mut player = Player::new(head.channels);
    let mut at = 0;
    for (_, frames) in &audio {
        for data in &frames.data {
            let samples = player.frame(&frames.kind, data);
            for i in 0..frames.kind.len {
                if kept.contains(&(at + i)) {
                    // To even: as the reference rounds. The cast clips.
                    let sample = |s: &Vec<f32>| (s[i] * head.gain).round_ties_even() as i16;
                    out.extend(samples.iter().map(sample));
                }
            }
            at += frames.kind.len;
        }
    }
    AudioBuffer::new(48_000, head.channels as u16, Samples::I16(out))
}

/// Which of the decoded samples to keep (RFC 7845, section 4): not the first
/// `skip`, nor those after the position that the last page gives.
fn kept(stream: &Stream, audio: &[(&Packet, Frames)], skip: usize) -> Range<usize> {
    let total: usize = audio.iter().map(|(_, frames)| frames.len()).sum();
    let mut end = total;
    if let (Some((first, _)), Some((last, _))) = (audio.first(), audio.last()) {
        let (first, last) = (first.page, last.page);
        // A stream cut out of a longer one does not start at 0.
        let on_first = audio.iter().take_while(|(p, _)| p.page == first);
        let len: usize = on_first.map(|(_, frames)| frames.len()).sum();
        let start = stream.pages[first].granule.saturating_sub(len as i64);
        let position = stream.pages[last].granule.saturating_sub(start.max(0));
        if stream.pages[last].eos {
            end = total.min(position.max(0) as usize);
        }
    }
    skip.min(end)..end
}

/// Samples in 2.5 ms.
const FADE: usize = 120;

/// The two decoders and what the last frame was.
struct Player {
    silk: Silk,
    celt: Celt,
    channels: usize,
    last: Option<Mode>,
    /// The last frame ended with a piece of CELT, for the next to go on from.
    led: bool,
}

impl Player {
    fn new(channels: usize) -> Self {
        Player {
            silk: Silk::new(),
            celt: Celt::new(channels),
            channels,
            last: None,
            led: false,
        }
    }

    /// Decodes a frame. Samples go up to 32768.
    fn frame(&mut self, kind: &Kind, data: &[u8]) -> Vec<Vec<f32>> {
        let mode = kind.mode;
        let mut out = vec![vec![0.0; kind.len]; self.channels];
        let had_celt = matches!(self.last, Some(Mode::Celt | Mode::Hybrid));
        let led = std::mem::take(&mut self.led);
        if data.len() <= 1 {
            // Left out, because nobody speaks or because it was lost.
            // shortcut: the reference goes on with noise or the last sound;
            // do that when files with gaps sound wrong.
            if had_celt {
                add(&mut out, &self.celt.gap(kind.len.min(960)));
            }
            return out;
        }
        let changed = self.last.is_some_and(|last| last != mode);
        let mut r = RangeDecoder::new(data);
        let speech = (mode != Mode::Celt).then(|| {
            if self.last == Some(Mode::Celt) {
                self.silk.reset();
            }
            let (ms, rate) = (kind.len / 48, kind.rate);
            self.silk
                .decode(&mut r, ms, rate, kind.channels, self.channels)
        });
        // 5 ms in CELT that cover a change of mode, at the start or the end.
        let (mut lead_in, mut lead_out) = (None, None);
        if let Some((data, at_start)) = lead(&mut r, mode) {
            if at_start {
                let bands = (0, kind.end);
                let mut r = RangeDecoder::new(data);
                lead_in = Some(self.celt.decode(&mut r, bands, kind.channels, 2 * FADE));
            } else {
                lead_out = Some(data);
            }
        }
        // After a hybrid frame the reference counts on both pieces. If only this
        // one came, it is heard, and the fade still changes what CELT builds on.
        let bridged = if lead_in.is_some() {
            led || self.last != Some(Mode::Hybrid)
        } else {
            led && mode != Mode::Silk
        };
        if changed && had_celt && !bridged {
            add(&mut out, &self.celt.fade_out(kind.end, FADE));
        }
        if mode != Mode::Silk {
            if changed && !led {
                self.celt.reset();
            }
            let start = if mode == Mode::Hybrid { 17 } else { 0 };
            let bands = (start, kind.end);
            let sound = self.celt.decode(&mut r, bands, kind.channels, kind.len);
            add(&mut out, &sound);
        }
        if let Some(speech) = speech {
            for (out, speech) in out.iter_mut().zip(speech) {
                for (out, v) in out.iter_mut().zip(speech) {
                    *out += f32::from(v);
                }
            }
        }
        self.led = lead_out.is_some();
        if let Some(data) = lead_out {
            self.celt.reset();
            let mut r = RangeDecoder::new(data);
            let bands = (0, kind.end);
            let sound = self.celt.decode(&mut r, bands, kind.channels, 2 * FADE);
            for (out, sound) in out.iter_mut().zip(&sound) {
                for (i, out) in out[kind.len - FADE..].iter_mut().enumerate() {
                    *out += self.celt.fade(i) * (sound[FADE + i] - *out);
                }
            }
        }
        if let Some(sound) = lead_in {
            for (out, sound) in out.iter_mut().zip(&sound) {
                out[..FADE].copy_from_slice(&sound[..FADE]);
                for (i, out) in out[FADE..2 * FADE].iter_mut().enumerate() {
                    *out = sound[FADE + i] + self.celt.fade(i) * (*out - sound[FADE + i]);
                }
            }
        }
        self.last = Some(mode);
        out
    }
}

fn add(out: &mut [Vec<f32>], more: &[Vec<f32>]) {
    for (out, more) in out.iter_mut().zip(more) {
        out.iter_mut().zip(more).for_each(|(out, v)| *out += v);
    }
}

/// The extra piece of CELT in a frame with SILK (RFC 6716, section 4.5.1), and
/// whether it is for the frame's start.
fn lead<'a>(r: &mut RangeDecoder<'a>, mode: Mode) -> Option<(&'a [u8], bool)> {
    let hybrid = mode == Mode::Hybrid;
    let least = if hybrid { 37 } else { 17 };
    if mode == Mode::Celt || r.tell() + least > r.len() || (hybrid && !r.chance(12)) {
        return None;
    }
    let at_start = r.chance(1);
    let count = if hybrid {
        r.uniform(256) as i32 + 2
    } else {
        (r.len() - r.tell()) >> 3
    };
    if r.tell() + 8 * count > r.len() {
        return None;
    }
    Some((r.split_off(count as usize), at_start))
}
