//! EBML elements (RFC 8794), and what Matroska (RFC 9559) says with them of
//! the sound.

use std::borrow::Cow;

use primateria_core::{Error, Result};

pub(crate) const EBML: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const CLUSTER: u32 = 0x1F43_B675;
const TRUNCATED: Error = Error::Corrupt("matroska: truncated");

/// The longest header that packets may have had stripped. `mkvmerge` strips up
/// to 4 bytes.
const MAX_STRIPPED: usize = 16;

/// The first sound track.
#[derive(Debug, Default)]
pub(crate) struct Sound<'a> {
    number: u64,
    /// `A_OPUS` and the like.
    pub codec: &'a [u8],
    /// The codec's own headers.
    pub private: &'a [u8],
    pub rate: f64,
    pub channels: u64,
    pub bits: u64,
    /// What every packet starts with and its block leaves out.
    stripped: &'a [u8],
    pub packets: Vec<Cow<'a, [u8]>>,
    /// Nanoseconds at the end of the last packet that are not to be heard.
    pub padding: u64,
}

impl<'a> Sound<'a> {
    pub fn open(input: &'a [u8]) -> Result<Self> {
        let mut file = Elements::new(input);
        if file.next()?.is_none_or(|e| e.id != EBML) {
            return Err(Error::Corrupt("matroska: no EBML header"));
        }
        let segment = loop {
            let element = file.next()?;
            let element = element.ok_or(Error::Corrupt("matroska: no segment"))?;
            if element.id == SEGMENT {
                break element.body;
            }
        };
        let rest = &input[file.at..];
        if [EBML, SEGMENT]
            .iter()
            .any(|id| rest.starts_with(&id.to_be_bytes()))
        {
            return Err(Error::UnsupportedFeature("matroska: chained files"));
        }

        const NO_SOUND: Error = Error::Corrupt("matroska: no sound track");
        let mut sound: Option<Sound> = None;
        let mut elements = Elements::new(segment);
        while let Some(element) = elements.next()? {
            match element.id {
                // Tracks
                0x1654_AE6B if sound.is_none() => sound = first_sound(element.body)?,
                // Its content comes next, up to the next cluster: that also reads
                // the ones of unknown size.
                CLUSTER => elements.at = element.start,
                // SimpleBlock
                0xA3 => sound.as_mut().ok_or(NO_SOUND)?.block(element.body, 0)?,
                // BlockGroup
                0xA0 => {
                    let (mut block, mut padding) = (None, 0);
                    let mut group = Elements::new(element.body);
                    while let Some(element) = group.next()? {
                        match element.id {
                            0xA1 => block = Some(element.body),
                            0x75A2 => padding = element.integer(),
                            _ => {}
                        }
                    }
                    if let Some(block) = block {
                        sound.as_mut().ok_or(NO_SOUND)?.block(block, padding)?;
                    }
                }
                _ => {}
            }
        }
        sound.ok_or(NO_SOUND)
    }

    /// Takes the packets of a block, if it is of this track.
    fn block(&mut self, block: &'a [u8], padding: i64) -> Result<()> {
        let (number, len) = number(block)?;
        if number != self.number {
            return Ok(());
        }
        // After a time of 2 bytes, flags.
        let (head, data) = block.split_at_checked(len + 3).ok_or(TRUNCATED)?;
        let packets = match head[len + 2] >> 1 & 3 {
            0 => vec![data],
            lacing => unlace(data, lacing)?,
        };
        for packet in packets.into_iter().filter(|p| !p.is_empty()) {
            self.packets.push(match self.stripped {
                [] => packet.into(),
                stripped => [stripped, packet].concat().into(),
            });
        }
        // shortcut: padding inside a track, as joined recordings have, stays in;
        // cut it too when such a file turns up.
        self.padding = padding.max(0) as u64;
        Ok(())
    }
}

/// The first `TrackEntry` that is of sound.
fn first_sound(tracks: &[u8]) -> Result<Option<Sound<'_>>> {
    let mut tracks = Elements::new(tracks);
    while let Some(track) = tracks.next()? {
        // A checksum may be there too.
        if track.id != 0xAE {
            continue;
        }
        let mut kind = 0;
        let mut sound = Sound {
            rate: 8000.0,
            channels: 1,
            ..Sound::default()
        };
        let mut encodings: &[u8] = &[];
        let mut entry = Elements::new(track.body);
        while let Some(element) = entry.next()? {
            match element.id {
                0xD7 => sound.number = element.unsigned(),
                0x83 => kind = element.unsigned(),
                // Zeros may fill it up.
                0x86 => sound.codec = element.body.split(|&b| b == 0).next().unwrap_or_default(),
                0x63A2 => sound.private = element.body,
                0x6D80 => encodings = element.body,
                0xE1 => {
                    let mut audio = Elements::new(element.body);
                    while let Some(element) = audio.next()? {
                        match element.id {
                            0xB5 => sound.rate = element.float(),
                            0x9F => sound.channels = element.unsigned(),
                            0x6264 => sound.bits = element.unsigned(),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        if kind == 2 {
            sound.stripped = stripped(encodings)?;
            return Ok(Some(sound));
        }
    }
    Ok(None)
}

/// What `ContentEncodings` say was stripped from the start of every packet.
fn stripped(encodings: &[u8]) -> Result<&[u8]> {
    const COMPRESSED: Error = Error::UnsupportedFeature("matroska: compressed sound");
    let mut encodings = Elements::new(encodings);
    let mut settings: &[u8] = &[];
    while let Some(encoding) = encodings.next()? {
        if encoding.id != 0x6240 {
            continue;
        }
        // The defaults: compression, with zlib.
        let (mut encrypted, mut algorithm) = (false, 0);
        if !settings.is_empty() {
            return Err(COMPRESSED);
        }
        let mut encoding = Elements::new(encoding.body);
        while let Some(element) = encoding.next()? {
            match element.id {
                0x5033 => encrypted = element.unsigned() == 1,
                0x5034 => {
                    let mut compression = Elements::new(element.body);
                    while let Some(element) = compression.next()? {
                        match element.id {
                            0x4254 => algorithm = element.unsigned(),
                            0x4255 => settings = element.body,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        if encrypted {
            return Err(Error::UnsupportedFeature("matroska: encrypted sound"));
        }
        if algorithm != 3 || settings.len() > MAX_STRIPPED {
            return Err(COMPRESSED);
        }
    }
    Ok(settings)
}

/// The packets that share a block: how many, less one, the sizes of all but the
/// last in the way that `lacing` says, and the packets.
pub(crate) fn unlace(data: &[u8], lacing: u8) -> Result<Vec<&[u8]>> {
    const BROKEN: Error = Error::Corrupt("matroska: bad lacing");
    let (&count, mut data) = data.split_first().ok_or(TRUNCATED)?;
    let count = usize::from(count);
    let mut sizes = Vec::with_capacity(count);
    match lacing {
        // Xiph's: bytes to add up, the last one under 255.
        1 => {
            while sizes.len() < count {
                let len = data.iter().take_while(|&&b| b == 255).count();
                let last = *data.get(len).ok_or(TRUNCATED)?;
                sizes.push(len * 255 + usize::from(last));
                data = &data[len + 1..];
            }
        }
        // All the same.
        2 if data.len() % (count + 1) == 0 => sizes.resize(count, data.len() / (count + 1)),
        2 => return Err(BROKEN),
        // EBML's: a number, and then how much each differs from the one before.
        _ => {
            let mut size = 0;
            while sizes.len() < count {
                let (value, len) = number(data)?;
                let middle = if sizes.is_empty() {
                    0
                } else {
                    (1 << (7 * len - 1)) - 1
                };
                size += value as i64 - middle;
                let fits = usize::try_from(size).ok().filter(|&s| s <= data.len());
                sizes.push(fits.ok_or(BROKEN)?);
                data = &data[len..];
            }
        }
    }
    let mut packets = Vec::with_capacity(count + 1);
    for size in sizes {
        let (packet, rest) = data.split_at_checked(size).ok_or(BROKEN)?;
        packets.push(packet);
        data = rest;
    }
    packets.push(data);
    Ok(packets)
}

/// The number at the start of `data`, whose first byte tells its length by its
/// first 1 bit, and that length: 1 to 8 bytes.
fn number(data: &[u8]) -> Result<(u64, usize)> {
    let first = *data.first().ok_or(TRUNCATED)?;
    let len = first.leading_zeros() as usize + 1;
    if len > 8 {
        return Err(Error::Corrupt("matroska: bad number"));
    }
    let bytes = data.get(..len).ok_or(TRUNCATED)?;
    let value = bytes.iter().fold(0, |v, &b| v << 8 | u64::from(b));
    Ok((value & !(1 << (7 * len)), len))
}

/// The elements in a piece of a file.
struct Elements<'a> {
    data: &'a [u8],
    at: usize,
}

struct Element<'a> {
    id: u32,
    /// Where its content starts in the piece.
    start: usize,
    body: &'a [u8],
}

impl<'a> Elements<'a> {
    fn new(data: &'a [u8]) -> Self {
        Elements { data, at: 0 }
    }

    /// The next element. One of unknown size takes all that is left.
    fn next(&mut self) -> Result<Option<Element<'a>>> {
        let rest = &self.data[self.at..];
        if rest.is_empty() {
            return Ok(None);
        }
        let (id, id_len) = number(rest)?;
        if id_len > 4 {
            return Err(Error::Corrupt("matroska: bad element"));
        }
        let (size, size_len) = number(&rest[id_len..])?;
        let content = &rest[id_len + size_len..];
        let start = self.at + id_len + size_len;
        let unknown = size == (1 << (7 * size_len)) - 1;
        let body = match usize::try_from(size) {
            _ if unknown => content,
            Ok(size) => content.get(..size).ok_or(TRUNCATED)?,
            Err(_) => return Err(TRUNCATED),
        };
        self.at = start + body.len();
        Ok(Some(Element {
            // The marker bit is part of the ID.
            id: id as u32 | 1 << (7 * id_len),
            start,
            body,
        }))
    }
}

impl Element<'_> {
    /// The last 8 bytes, if there are more.
    fn unsigned(&self) -> u64 {
        self.body.iter().fold(0, |v, &b| v << 8 | u64::from(b))
    }

    fn integer(&self) -> i64 {
        let unused = 64 - 8 * self.body.len().min(8) as u32;
        // An empty one is 0.
        (self.unsigned().checked_shl(unused).unwrap_or(0) as i64) >> unused.min(63)
    }

    fn float(&self) -> f64 {
        match self.body.len() {
            4 => f32::from_bits(self.unsigned() as u32).into(),
            8 => f64::from_bits(self.unsigned()),
            _ => 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(number(&[0x81]).unwrap(), (1, 1));
        assert_eq!(number(&[0x40, 0x02, 9]).unwrap(), (2, 2));
        let long = [1, 0, 0, 0, 0, 0, 1, 0];
        assert_eq!(number(&long).unwrap(), (256, 8));
        assert!(matches!(number(&[0, 1]), Err(Error::Corrupt(_))));
        assert!(matches!(number(&[0x40]), Err(Error::Corrupt(_))));
        assert!(matches!(number(&[]), Err(Error::Corrupt(_))));
        let integer = |body: &[u8]| {
            let (id, start) = (0, 0);
            Element { id, start, body }.integer()
        };
        assert_eq!(integer(&[]), 0);
        assert_eq!(integer(&[0xFF]), -1);
        assert_eq!(integer(&[0, 0xFF]), 255);
        assert_eq!(integer(&[0x80, 0, 0, 0, 0, 0, 0, 0]), i64::MIN);
    }

    #[test]
    fn lacing() {
        let long = [7; 300];
        let packets: Vec<&[u8]> = vec![b"abc", &long, b"", b"de"];
        let body = packets.concat();
        // 300 is 297 more than 3, and 0 is 300 less.
        let ebml = [&[3, 0x83, 0x61, 0x28, 0x5E, 0xD3][..], &body].concat();
        assert_eq!(unlace(&ebml, 3).unwrap(), packets);
        let xiph = [&[3, 3, 255, 45, 0][..], &body].concat();
        assert_eq!(unlace(&xiph, 1).unwrap(), packets);
        assert_eq!(unlace(b"\x02aabbcc", 2).unwrap(), [b"aa", b"bb", b"cc"]);
        for (data, lacing) in [
            (&b"\x02aabbc"[..], 2),
            (b"\x01\x09abc", 1),
            (b"\x01\xFF", 1),
            (b"\x01\x89abc", 3),
            (b"\x02\x81\x81abc", 3),
            (b"", 1),
        ] {
            assert!(
                matches!(unlace(data, lacing), Err(Error::Corrupt(_))),
                "{data:?}"
            );
        }
    }
}
