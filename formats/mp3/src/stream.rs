//! Splits the audio bytes into frames, resynchronising over junk.

use primateria_core::{Error, Limits, Result};

use crate::header::{parse, Header};

#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    pub pos: usize,
    /// One past the last byte; less than `pos + frame_len` for a final frame
    /// cut short by the end of the input.
    pub end: usize,
    pub header: Header,
}

/// Every frame in `data[start..]`.
///
/// The first frame, and the first after junk, must be confirmed: the header
/// at `pos + frame_len` belongs to the same stream (ffmpeg's test), or the
/// input ends at or just past that point. A frame right where the previous
/// one ends only needs a matching header, and may be cut short by the end
/// of the input.
///
/// Errors: `UnsupportedFeature("mp3: Layer I/II")` when the first confirmed
/// frame is Layer I or II; `UnsupportedFeature("mp3: free-format bitrate")`
/// when no frame is found and the input starts with a free-format Layer III
/// header; `UnsupportedFeature("mp3: sample rate change")` and `("mp3:
/// channel count change")` for a confirmed frame that changes either;
/// `LimitExceeded("audio samples")` as soon as the frames hold more samples
/// than `limits` allow, so the list stays bounded.
pub(crate) fn frames(data: &[u8], start: usize, limits: &Limits) -> Result<Vec<Frame>> {
    let mut frames = Vec::new();
    let mut samples = 0u64;
    let mut pos = start;
    let mut stream: Option<Header> = None;
    while pos < data.len() {
        let next = stream.and_then(|s| {
            let h = parse(&data[pos..])?;
            let len = h.frame_len()?;
            (h.same_stream(&s) && h.channels() == s.channels()).then_some((pos, h, len))
        });
        let (at, header, len) = match next {
            Some(found) => found,
            None => match resync(data, pos) {
                Some(found) => found,
                None => break,
            },
        };
        if header.layer != 3 {
            if stream.is_none() {
                return Err(Error::UnsupportedFeature("mp3: Layer I/II"));
            }
            pos = at + 1;
            continue;
        }
        if let Some(s) = stream {
            if header.sample_rate() != s.sample_rate() {
                return Err(Error::UnsupportedFeature("mp3: sample rate change"));
            }
            if header.channels() != s.channels() {
                return Err(Error::UnsupportedFeature("mp3: channel count change"));
            }
        }
        samples += (header.samples() * header.channels()) as u64;
        limits.check_audio_samples(samples)?;
        let end = at.saturating_add(len).min(data.len());
        frames.push(Frame {
            pos: at,
            end,
            header,
        });
        stream = Some(header);
        pos = end;
    }
    if frames.is_empty() {
        if let Some(h) = data.get(start..).and_then(parse) {
            if h.layer == 3 && h.bitrate_index == 0 {
                return Err(Error::UnsupportedFeature("mp3: free-format bitrate"));
            }
        }
    }
    Ok(frames)
}

/// The first confirmed frame at or after `from`, of any layer.
fn resync(data: &[u8], from: usize) -> Option<(usize, Header, usize)> {
    (from..data.len().saturating_sub(3)).find_map(|at| {
        if data[at] != 0xFF || data[at + 1] & 0xE0 != 0xE0 {
            return None;
        }
        let h = parse(&data[at..])?;
        let len = h.frame_len()?;
        let next = at.checked_add(len)?;
        let confirmed = match data.get(next..) {
            None => false,
            Some(rest) if rest.len() < 4 => true,
            Some(rest) => parse(rest).is_some_and(|n| n.same_stream(&h)),
        };
        confirmed.then_some((at, h, len))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame of `len` bytes: the header, then filler.
    fn frame(header: [u8; 4], filler: u8) -> Vec<u8> {
        let mut bytes = header.to_vec();
        bytes.resize(parse(&header).unwrap().frame_len().unwrap(), filler);
        bytes
    }

    const STEREO_44K: [u8; 4] = [0xFF, 0xFB, 0x90, 0x64]; // 417 bytes
    const MONO_44K: [u8; 4] = [0xFF, 0xFB, 0x90, 0xC4];
    const STEREO_48K: [u8; 4] = [0xFF, 0xFB, 0x94, 0x64];

    fn positions(data: &[u8]) -> Result<Vec<(usize, usize)>> {
        Ok(frames(data, 0, &Limits::default())?
            .iter()
            .map(|f| (f.pos, f.end))
            .collect())
    }

    #[test]
    fn follows_frames_and_skips_junk_between_them() {
        let one = frame(STEREO_44K, 0);
        let mut data = one.repeat(2);
        data.extend_from_slice(b"junk\xFF\xFB");
        data.extend_from_slice(&one.repeat(2));
        assert_eq!(
            positions(&data).unwrap(),
            [(0, 417), (417, 834), (840, 1257), (1257, 1674)]
        );
    }

    #[test]
    fn a_lone_or_cut_frame_counts_only_when_confirmed() {
        let one = frame(STEREO_44K, 0);
        assert_eq!(positions(&one).unwrap(), [(0, 417)]);
        assert_eq!(positions(&one[..400]).unwrap(), []);
        let mut two = one.repeat(2);
        two.truncate(417 + 300);
        assert_eq!(positions(&two).unwrap(), [(0, 417), (417, 717)]);
        assert_eq!(positions(&two[..419]).unwrap(), [(0, 417)]);
    }

    #[test]
    fn changes_mid_stream_are_unsupported() {
        let mut rate = frame(STEREO_44K, 0).repeat(2);
        rate.extend_from_slice(&frame(STEREO_48K, 0).repeat(2));
        assert!(matches!(
            positions(&rate),
            Err(Error::UnsupportedFeature("mp3: sample rate change"))
        ));
        let mut channels = frame(STEREO_44K, 0).repeat(2);
        channels.extend_from_slice(&frame(MONO_44K, 0).repeat(2));
        assert!(matches!(
            positions(&channels),
            Err(Error::UnsupportedFeature("mp3: channel count change"))
        ));
    }

    #[test]
    fn other_layers_and_free_format_are_unsupported() {
        let layer2 = frame([0xFF, 0xFD, 0x90, 0x00], 0).repeat(2);
        assert!(matches!(
            positions(&layer2),
            Err(Error::UnsupportedFeature("mp3: Layer I/II"))
        ));
        let mut free = vec![0xFF, 0xFB, 0x00, 0x64];
        free.resize(300, 0);
        assert!(matches!(
            positions(&free),
            Err(Error::UnsupportedFeature("mp3: free-format bitrate"))
        ));
        assert_eq!(positions(b"not an mp3 at all").unwrap(), []);
    }

    #[test]
    fn the_frame_list_stays_under_the_sample_limit() {
        let data = frame(STEREO_44K, 0).repeat(3);
        let limits = Limits {
            max_audio_samples: 2 * 2304 - 1,
            ..Limits::default()
        };
        assert!(matches!(
            frames(&data, 0, &limits),
            Err(Error::LimitExceeded("audio samples"))
        ));
    }
}
