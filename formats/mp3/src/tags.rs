//! Tags around and inside the audio: ID3v2 at the start, APEv2 and ID3v1 at
//! the end, and the Xing/Info/VBRI header frame with its LAME gapless info.

use crate::header::Header;

/// Bytes of the ID3v2 tag at the start of `data` (header, body and the
/// optional footer), or `None` without a well-formed ID3v2 header. The length
/// may run past the end of `data`.
pub(crate) fn id3v2_len(data: &[u8]) -> Option<usize> {
    let h = data.get(..10)?;
    if &h[..3] != b"ID3" || h[3] == 0xFF || h[4] == 0xFF || h[6..].iter().any(|&b| b >= 0x80) {
        return None;
    }
    let size = h[6..]
        .iter()
        .fold(0usize, |acc, &b| (acc << 7) | usize::from(b));
    let footer = if h[5] & 0x10 != 0 { 10 } else { 0 };
    Some(10 + size + footer)
}

/// Where the audio starts: after every ID3v2 tag at the front.
pub(crate) fn audio_start(data: &[u8]) -> usize {
    let mut start = 0;
    while let Some(len) = data.get(start..).and_then(id3v2_len) {
        start = start.saturating_add(len).min(data.len());
    }
    start
}

/// Where the audio ends: before any trailing ID3v1 tag and APEv2 tag, in
/// either order.
pub(crate) fn audio_end(data: &[u8], start: usize) -> usize {
    let mut end = data.len();
    loop {
        let audio = &data[start..end];
        if audio.len() >= 128 && audio[audio.len() - 128..].starts_with(b"TAG") {
            end -= 128;
            continue;
        }
        if audio.len() >= 32 && audio[audio.len() - 32..].starts_with(b"APETAGEX") {
            let footer = &audio[audio.len() - 32..];
            let le32 = |at: usize| {
                u32::from_le_bytes([footer[at], footer[at + 1], footer[at + 2], footer[at + 3]])
            };
            // The size counts the items and the footer; bit 31 of the flags
            // says a 32-byte header comes first.
            let header = if le32(20) & 0x8000_0000 != 0 { 32 } else { 0 };
            let len = (le32(12) as usize).saturating_add(header);
            if (32..=audio.len()).contains(&len) {
                end -= len;
                continue;
            }
        }
        return end;
    }
}

/// What the first frame says when it is a Xing, Info or VBRI header frame.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VbrInfo {
    /// The frame holds a frame count or byte count, so it is a tag, not audio.
    pub is_tag: bool,
    /// Audio frames according to the tag; 0 when absent.
    pub frames: u32,
    /// Encoder delay and end padding from a LAME/Lavf/Lavc tag.
    pub gapless: Option<(u32, u32)>,
}

/// Reads the tags of the frame at the start of `data` the way ffmpeg's mp3
/// demuxer does (`mp3_parse_vbr_tags`): fields are read from the input
/// itself, so a short frame cannot hide them, and missing bytes read as zero.
pub(crate) fn vbr_info(data: &[u8], header: &Header) -> VbrInfo {
    let be = |at: usize, n: usize| {
        (0..n).fold(0u32, |acc, i| {
            (acc << 8) | u32::from(data.get(at + i).copied().unwrap_or(0))
        })
    };
    let mut info = VbrInfo::default();
    let mut bytes = 0;
    // The Xing/Info tag follows the side information, whatever the CRC bit.
    let mut at = 4 + header.side_info_len();
    if matches!(data.get(at..at + 4), Some(b"Xing" | b"Info")) {
        let flags = be(at + 4, 4);
        at += 8;
        if flags & 1 != 0 {
            info.frames = be(at, 4);
            at += 4;
        }
        if flags & 2 != 0 {
            bytes = be(at, 4);
            at += 4;
        }
        if flags & 4 != 0 {
            at += 100;
        }
        if flags & 8 != 0 {
            at += 4;
        }
        // LAME extension: a 9-byte encoder string, 12 bytes we skip, then
        // 12 bits of delay and 12 bits of padding.
        let encoder = data.get(at..at + 4);
        if matches!(encoder, Some(b"LAME" | b"Lavf" | b"Lavc")) {
            let v = be(at + 21, 3);
            info.gapless = Some((v >> 12, v & 0xFFF));
        }
    }
    // VBRI sits 32 bytes after the header, whatever the channel count.
    if matches!(data.get(36..40), Some(b"VBRI")) && be(40, 2) == 1 {
        bytes = be(46, 4);
        info.frames = be(50, 4);
    }
    info.is_tag = info.frames != 0 || bytes != 0;
    info
}

/// Decoder delay of the MPEG audio synthesis: ffmpeg adds it to the encoder
/// delay (528 + 1).
const DECODER_DELAY: i64 = 529;

/// ffmpeg's gapless trimming, frame by frame, so that the output has the
/// same samples as `ffmpeg -i x.mp3 -f s16le` (ffmpeg 6.0, `mp3dec.c`
/// `mp3_parse_info_tag` and `demux.c`/`decode.c`):
///
/// - With a LAME, Lavf or Lavc tag giving `delay` and `padding`, the first
///   `delay + 529` samples are skipped, across frames if need be.
/// - If the tag also has a frame count `n` (`spf` samples per frame), the
///   samples of audio frame `k` (`[k*spf, (k+1)*spf)`) get "discard padding"
///   when that range ends at or after `first = n*spf - padding + 529` and
///   starts before `last = n*spf`: the last `min(end - first, spf)` samples
///   are dropped, but only if that many are left after the skip. Frames past
///   `last` (a file longer than its tag says) are kept whole.
/// - A frame carrying discard padding resets any start skip still pending,
///   because ffmpeg's side data for it says "skip 0".
/// - Without such a tag nothing is trimmed: every frame gives `spf` samples.
#[derive(Debug, Clone)]
pub(crate) struct Trim {
    skip: i64,
    first: i64,
    last: i64,
    spf: i64,
}

impl Trim {
    pub fn new(info: &VbrInfo, spf: usize) -> Self {
        let spf = spf as i64;
        let (delay, padding) = info.gapless.unwrap_or((0, 0));
        let gapless = info.gapless.is_some();
        let frames = i64::from(info.frames);
        Trim {
            skip: if gapless {
                i64::from(delay) + DECODER_DELAY
            } else {
                0
            },
            first: if gapless && frames > 0 {
                frames * spf - i64::from(padding) + DECODER_DELAY
            } else {
                i64::MAX
            },
            last: if gapless && frames > 0 {
                frames * spf
            } else {
                0
            },
            spf,
        }
    }

    /// The samples kept from audio frame `k` (frames are taken in order), as
    /// an offset and a count within the frame.
    pub fn frame(&mut self, k: usize) -> (usize, usize) {
        let start = k as i64 * self.spf;
        let end = start + self.spf;
        let discard = if end >= self.first && start < self.last {
            (end - self.first).min(self.spf)
        } else {
            0
        };
        if k > 0 && discard > 0 {
            self.skip = 0;
        }
        let mut offset = 0;
        let mut count = self.spf;
        if self.skip > 0 {
            if count <= self.skip {
                self.skip -= count;
                return (0, 0);
            }
            offset = self.skip;
            count -= self.skip;
            self.skip = 0;
        }
        if discard > 0 && discard <= count {
            count -= discard;
        }
        (offset as usize, count as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::header::parse;

    #[test]
    fn id3v2_length_is_syncsafe_with_optional_footer() {
        let mut tag = b"ID3\x04\x00\x00\x00\x00\x02\x01".to_vec();
        assert_eq!(id3v2_len(&tag), Some(10 + 257));
        tag[5] = 0x10;
        assert_eq!(id3v2_len(&tag), Some(10 + 257 + 10));
        tag[9] = 0x80;
        assert_eq!(id3v2_len(&tag), None, "not syncsafe");
        assert_eq!(id3v2_len(b"ID3\x04\x00\x00\x00\x00\x00"), None, "short");
        assert_eq!(
            id3v2_len(b"ID3\xFF\x00\x00\x00\x00\x00\x00"),
            None,
            "version"
        );
    }

    #[test]
    fn audio_start_skips_consecutive_tags_and_stops_at_the_end() {
        let mut data = b"ID3\x03\x00\x00\x00\x00\x00\x02xxID3\x03\x00\x00\x00\x00\x00\x00".to_vec();
        data.extend_from_slice(&[0xFF, 0xFB]);
        assert_eq!(audio_start(&data), 22);
        assert_eq!(audio_start(b"ID3\x03\x00\x00\x00\x00\x7F\x7F"), 10);
    }

    #[test]
    fn audio_end_cuts_id3v1_and_ape_tags() {
        let mut data = vec![0xAA; 100];
        let mut ape = vec![0u8; 40];
        ape.extend_from_slice(b"APETAGEX");
        ape.extend_from_slice(&2000u32.to_le_bytes());
        ape.extend_from_slice(&(40u32 + 32).to_le_bytes());
        ape.extend_from_slice(&0u32.to_le_bytes());
        ape.extend_from_slice(&0x8000_0000u32.to_le_bytes());
        ape.extend_from_slice(&[0; 8]);
        // A header-flagged tag: 32 header bytes, then items and footer.
        let mut tagged = data.clone();
        tagged.extend_from_slice(&[0; 32]);
        tagged.extend_from_slice(&ape);
        let mut id3v1 = b"TAG".to_vec();
        id3v1.resize(128, 0);
        tagged.extend_from_slice(&id3v1);
        assert_eq!(audio_end(&tagged, 0), 100);
        // A claimed size past the start is not a tag.
        data.extend_from_slice(&ape[..40]);
        let mut bad = ape.clone();
        bad[52..56].copy_from_slice(&5000u32.to_le_bytes());
        data.extend_from_slice(&bad[40..]);
        assert_eq!(audio_end(&data, 0), data.len());
    }

    fn info_frame(flags: u32, encoder: &[u8; 4], delay: u32, padding: u32) -> Vec<u8> {
        let mut frame = vec![0xFF, 0xFB, 0x90, 0x64];
        frame.resize(4 + 32, 0);
        frame.extend_from_slice(b"Info");
        frame.extend_from_slice(&flags.to_be_bytes());
        frame.extend_from_slice(&20u32.to_be_bytes());
        frame.extend_from_slice(&9999u32.to_be_bytes());
        frame.extend_from_slice(&[0; 100]);
        frame.extend_from_slice(&[0; 4]);
        frame.extend_from_slice(encoder);
        frame.extend_from_slice(&[0; 17]);
        let v = (delay << 12) | padding;
        frame.extend_from_slice(&v.to_be_bytes()[1..]);
        frame
    }

    #[test]
    fn reads_xing_frames_and_lame_gapless() {
        let frame = info_frame(0xF, b"LAME", 576, 1234);
        let header = parse(&frame).unwrap();
        let info = vbr_info(&frame, &header);
        assert_eq!(
            info,
            VbrInfo {
                is_tag: true,
                frames: 20,
                gapless: Some((576, 1234))
            }
        );
        let other = vbr_info(&info_frame(0xF, b"Fhg ", 576, 1234), &header);
        assert_eq!(other.gapless, None);
        // Without frame and byte counts ffmpeg decodes the frame as audio.
        let bare = vbr_info(&info_frame(0x0, b"LAME", 1, 2), &header);
        assert!(!bare.is_tag);
        assert_eq!(vbr_info(&frame[..4], &header), VbrInfo::default());
    }

    #[test]
    fn reads_vbri() {
        let mut frame = vec![0xFF, 0xFB, 0x90, 0x64];
        frame.resize(36, 0);
        frame.extend_from_slice(b"VBRI\x00\x01\x00\x00\x00\x00");
        frame.extend_from_slice(&5000u32.to_be_bytes());
        frame.extend_from_slice(&42u32.to_be_bytes());
        let info = vbr_info(&frame, &parse(&frame).unwrap());
        assert_eq!(
            info,
            VbrInfo {
                is_tag: true,
                frames: 42,
                gapless: None
            }
        );
    }

    fn kept(info: VbrInfo, spf: usize, frames: usize) -> Vec<(usize, usize)> {
        let mut trim = Trim::new(&info, spf);
        (0..frames).map(|k| trim.frame(k)).collect()
    }

    #[test]
    fn trims_like_ffmpeg() {
        // 3 frames of 1152 for 1000 samples: delay 576, padding 3456 - 1576.
        let info = VbrInfo {
            is_tag: true,
            frames: 3,
            gapless: Some((576, 1880)),
        };
        assert_eq!(kept(info, 1152, 3), [(1105, 47), (0, 953), (0, 0)]);
        let total: usize = kept(info, 1152, 3).iter().map(|k| k.1).sum();
        assert_eq!(total, 3 * 1152 - 576 - 1880);
        // Frames past the tag's count are kept whole.
        let short = VbrInfo {
            is_tag: true,
            frames: 2,
            gapless: Some((0, 0)),
        };
        assert_eq!(
            kept(short, 1152, 4),
            [(529, 623), (0, 1152), (0, 1152), (0, 1152)]
        );
        // No tag, no trim.
        assert_eq!(kept(VbrInfo::default(), 576, 2), [(0, 576), (0, 576)]);
        // The skip spans frames.
        let long = VbrInfo {
            is_tag: true,
            frames: 0,
            gapless: Some((1000, 0)),
        };
        assert_eq!(kept(long, 576, 3), [(0, 0), (0, 0), (377, 199)]);
    }
}
