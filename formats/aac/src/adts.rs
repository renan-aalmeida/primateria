//! ADTS: the header in front of every frame of an `.aac` file.

use primateria_core::{Error, Limits, Result};

/// Samples per channel of a frame.
pub(crate) const FRAME: usize = 1024;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Header {
    /// 1 is AAC-LC.
    pub(crate) profile: u8,
    /// Index of the sample rate in `tables::RATES`.
    pub(crate) rate: usize,
    /// 0 when the frame itself says which channels it has.
    pub(crate) channels: u8,
    /// Bytes of the header, with its CRC, and of the whole frame.
    header: usize,
    pub(crate) len: usize,
    /// Blocks of `FRAME` samples in the frame, less one.
    blocks: u8,
}

impl Header {
    /// The header at the start of `data`.
    pub(crate) fn parse(data: &[u8]) -> Option<Self> {
        let &[sync, a, b, c, d, e, f] = data.first_chunk()?;
        // The sync word, then the MPEG version (either), and layer 0.
        if sync != 0xFF || a & 0xF6 != 0xF0 {
            return None;
        }
        let header = Header {
            profile: b >> 6,
            rate: usize::from(b >> 2 & 15),
            channels: (b & 1) << 2 | c >> 6,
            header: if a & 1 == 1 { 7 } else { 9 },
            len: usize::from(c & 3) << 11 | usize::from(d) << 3 | usize::from(e >> 5),
            blocks: f & 3,
        };
        (header.rate < 13 && header.len >= header.header).then_some(header)
    }

    pub(crate) fn same_stream(&self, other: &Header) -> bool {
        (self.profile, self.rate, self.channels) == (other.profile, other.rate, other.channels)
    }
}

/// The length of the ID3v2 tag that may come first, as in the parts of an
/// HLS stream.
pub(crate) fn tag_len(data: &[u8]) -> usize {
    match data.first_chunk() {
        Some(&[b'I', b'D', b'3', _, _, _, a, b, c, d]) => {
            let digits = [a, b, c, d].map(|v| usize::from(v & 0x7F));
            10 + digits.into_iter().fold(0, |len, digit| len << 7 | digit)
        }
        _ => 0,
    }
}

/// The payload of every frame, and the first one's header. What is between
/// frames is passed over; the first frame, and the first after such a gap,
/// must have another of the same stream, or the end, right after it.
pub(crate) fn frames<'a>(input: &'a [u8], limits: &Limits) -> Result<(Header, Vec<&'a [u8]>)> {
    let mut frames = Vec::new();
    let mut at = tag_len(input);
    let mut stream: Option<Header> = None;
    let mut found = false;
    while let Some(data) = input.get(at..).filter(|data| data.len() >= 7) {
        let header = Header::parse(data).filter(|h| match data.get(h.len..) {
            _ if found => stream.is_some_and(|s| s.same_stream(h)),
            Some(rest) if rest.len() >= 7 => Header::parse(rest).is_some_and(|n| n.same_stream(h)),
            Some(_) => true,
            None => false,
        });
        found = header.is_some();
        let Some(header) = header else {
            at += 1;
            continue;
        };
        if stream.is_some_and(|s| !s.same_stream(&header)) {
            return Err(Error::UnsupportedFeature(
                "aac: sample rate or channels change",
            ));
        }
        if header.blocks > 0 {
            return Err(Error::UnsupportedFeature("aac: several blocks in a frame"));
        }
        stream = Some(header);
        let end = header.len.min(data.len());
        frames.push(data.get(header.header..end).unwrap_or_default());
        let samples = (frames.len() * FRAME) as u64 * u64::from(header.channels.max(1));
        limits.check_audio_samples(samples)?;
        at += end;
    }
    let header = stream.ok_or(Error::Corrupt("aac: no frame"))?;
    Ok((header, frames))
}
