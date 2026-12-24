//! The boxes of a movie that lead to the packets of its first sound track.

use std::ops::Range;

use primateria_core::{Error, Limits, Result};

const TRUNCATED: Error = Error::Corrupt("mp4: truncated box");
const SEVERAL_DESCRIPTIONS: Error = Error::UnsupportedFeature("mp4: several sample descriptions");

fn u16_at(body: &[u8], at: usize) -> Result<u16> {
    let bytes = body.get(at..).and_then(|rest| rest.first_chunk());
    bytes.map(|b| u16::from_be_bytes(*b)).ok_or(TRUNCATED)
}

fn u32_at(body: &[u8], at: usize) -> Result<u32> {
    let bytes = body.get(at..).and_then(|rest| rest.first_chunk());
    bytes.map(|b| u32::from_be_bytes(*b)).ok_or(TRUNCATED)
}

fn u64_at(body: &[u8], at: usize) -> Result<u64> {
    let bytes = body.get(at..).and_then(|rest| rest.first_chunk());
    bytes.map(|b| u64::from_be_bytes(*b)).ok_or(TRUNCATED)
}

/// The boxes in `rest`: type and content of each. A few bytes at the end that
/// are no box are ignored, as QuickTime ends some lists with four zeros.
pub(crate) struct Boxes<'a> {
    pub(crate) rest: &'a [u8],
}

impl<'a> Boxes<'a> {
    pub(crate) fn next(&mut self) -> Result<Option<([u8; 4], &'a [u8])>> {
        let Some(&[a, b, c, d, kind @ ..]) = self.rest.first_chunk::<8>() else {
            return Ok(None);
        };
        let (header, size) = match u32::from_be_bytes([a, b, c, d]) {
            0 => (8, self.rest.len()),
            1 => (
                16,
                usize::try_from(u64_at(self.rest, 8)?).map_err(|_| TRUNCATED)?,
            ),
            size => (8, size as usize),
        };
        let body = self.rest.get(header..size).ok_or(TRUNCATED)?;
        self.rest = &self.rest[size..];
        Ok(Some((kind, body)))
    }
}

/// The first box of type `kind` in `body`.
pub(crate) fn find<'a>(body: &'a [u8], kind: &[u8; 4]) -> Result<Option<&'a [u8]>> {
    let mut boxes = Boxes { rest: body };
    while let Some((found, content)) = boxes.next()? {
        if found == *kind {
            return Ok(Some(content));
        }
    }
    Ok(None)
}

/// `find`, down a path of boxes that must be there.
pub(crate) fn need<'a>(mut body: &'a [u8], path: &[&[u8; 4]]) -> Result<&'a [u8]> {
    for kind in path {
        body = find(body, kind)?.ok_or(Error::Corrupt("mp4: missing box"))?;
    }
    Ok(body)
}

/// The entries of a table box: a version and flags, a count, and `N` bytes
/// for each.
fn table<const N: usize>(body: &[u8]) -> Result<&[[u8; N]]> {
    let count = u32_at(body, 4)? as usize;
    let entries = body[8..].as_chunks().0;
    entries.get(..count).ok_or(TRUNCATED)
}

/// Ticks per second of an `mvhd` or `mdhd` box.
fn timescale(header: &[u8]) -> Result<u32> {
    let at = if header.first() == Some(&1) { 20 } else { 12 };
    match u32_at(header, at)? {
        0 => Err(Error::Corrupt("mp4: zero timescale")),
        ticks => Ok(ticks),
    }
}

/// The first sound track of a file.
pub(crate) struct Track<'a> {
    input: &'a [u8],
    movie_timescale: u32,
    timescale: u32,
    edits: Option<&'a [u8]>,
    /// The codec's name and what the sample description says of it.
    pub(crate) codec: [u8; 4],
    description: &'a [u8],
    /// The size of every packet, or 0 and one size each.
    size: u32,
    sizes: &'a [[u8; 4]],
    packets: u32,
    /// Runs of chunks with the same number of packets.
    runs: &'a [[u8; 12]],
    chunks: Chunks<'a>,
    /// For a fragmented file, whose fragments list more packets: the track's
    /// number, and the size of a packet that has none of its own.
    fragments: Option<(u32, u32)>,
}

/// Where each chunk of packets starts in the file.
enum Chunks<'a> {
    Short(&'a [[u8; 4]]),
    Long(&'a [[u8; 8]]),
}

impl<'a> Track<'a> {
    /// The first sound track of the movie in `input`.
    pub(crate) fn open(input: &'a [u8]) -> Result<Self> {
        let movie = find(input, b"moov")?.ok_or(Error::Corrupt("mp4: no moov box"))?;
        let movie_timescale = timescale(need(movie, &[b"mvhd"])?)?;
        let mut boxes = Boxes { rest: movie };
        while let Some((kind, track)) = boxes.next()? {
            if kind != *b"trak" {
                continue;
            }
            let media = need(track, &[b"mdia"])?;
            if need(media, &[b"hdlr"])?.get(8..12) != Some(b"soun") {
                continue;
            }
            let samples = need(media, &[b"minf", b"stbl"])?;
            let mut descriptions = Boxes {
                rest: need(samples, &[b"stsd"])?.get(8..).ok_or(TRUNCATED)?,
            };
            let first = descriptions.next()?;
            let (codec, description) = first.ok_or(Error::Corrupt("mp4: missing box"))?;
            let sizes = need(samples, &[b"stsz"])?;
            let (size, packets) = (u32_at(sizes, 4)?, u32_at(sizes, 8)?);
            let chunks = match find(samples, b"stco")? {
                Some(chunks) => Chunks::Short(table(chunks)?),
                None => Chunks::Long(table(need(samples, &[b"co64"])?)?),
            };
            let fragments = match find(movie, b"mvex")? {
                Some(defaults) => {
                    let header = need(track, &[b"tkhd"])?;
                    let wide = header.first() == Some(&1);
                    let number = u32_at(header, if wide { 20 } else { 12 })?;
                    Some((number, default_size(defaults, number)?))
                }
                None => None,
            };
            let edits = match find(track, b"edts")? {
                Some(edits) => find(edits, b"elst")?,
                None => None,
            };
            return Ok(Track {
                input,
                movie_timescale,
                timescale: timescale(need(media, &[b"mdhd"])?)?,
                edits,
                codec,
                description,
                size,
                sizes: if size == 0 { table(&sizes[4..])? } else { &[] },
                packets,
                runs: table(need(samples, &[b"stsc"])?)?,
                chunks,
                fragments,
            });
        }
        Err(Error::Corrupt("mp4: no sound track"))
    }

    /// The box of type `kind` in the sample description, where QuickTime may
    /// put it in a `wave` box.
    pub(crate) fn setup(&self, kind: &[u8; 4]) -> Result<&'a [u8]> {
        let header = match u16_at(self.description, 8)? {
            1 => 28 + 16,
            2 => 28 + 36,
            _ => 28,
        };
        let extensions = self.description.get(header..).ok_or(TRUNCATED)?;
        match find(extensions, b"wave")? {
            Some(wave) => need(wave, &[kind]),
            None => need(extensions, &[kind]),
        }
    }

    /// Calls `each` with every packet, in order.
    pub(crate) fn packets(&self, mut each: impl FnMut(&'a [u8]) -> Result<()>) -> Result<()> {
        let mut left = self.input.len();
        let mut packet = |at: usize, size: u32| {
            let end = at.saturating_add(size as usize);
            let data = self.input.get(at..end);
            let data = data.ok_or(Error::Corrupt("mp4: packet past the end"))?;
            // Else a small file could hold any number of packets.
            left = left
                .checked_sub(data.len())
                .ok_or(Error::Corrupt("mp4: packets overlap"))?;
            each(data)?;
            Ok(end)
        };
        self.listed(&mut packet)?;
        match self.fragments {
            Some((number, size)) => self.fragmented(number, size, &mut packet),
            None => Ok(()),
        }
    }

    /// Calls `each` with the place and size of the packets that the movie box
    /// lists; it returns where they end.
    fn listed(&self, each: &mut impl FnMut(usize, u32) -> Result<usize>) -> Result<()> {
        let mut runs = self.runs.iter().peekable();
        let mut in_chunk = 0;
        let mut packet = 0;
        let chunks = match self.chunks {
            Chunks::Short(chunks) => chunks.len(),
            Chunks::Long(chunks) => chunks.len(),
        };
        for chunk in 0..chunks {
            while let Some(run) =
                runs.next_if(|run| u32_at(*run, 0).is_ok_and(|n| n as usize <= chunk + 1))
            {
                in_chunk = u32_at(run, 4)?;
                if u32_at(run, 8)? != 1 {
                    return Err(SEVERAL_DESCRIPTIONS);
                }
            }
            let start = match self.chunks {
                Chunks::Short(chunks) => u64::from(u32::from_be_bytes(chunks[chunk])),
                Chunks::Long(chunks) => u64::from_be_bytes(chunks[chunk]),
            };
            let mut at = usize::try_from(start).unwrap_or(usize::MAX);
            for _ in 0..in_chunk.min(self.packets - packet) {
                let size = match self.sizes.get(packet as usize) {
                    Some(&size) => u32::from_be_bytes(size),
                    None => self.size,
                };
                (at, packet) = (each(at, size)?, packet + 1);
            }
        }
        if packet < self.packets {
            return Err(Error::Corrupt("mp4: packets in no chunk"));
        }
        Ok(())
    }

    /// The same for the packets that the fragments list.
    fn fragmented(
        &self,
        number: u32,
        default_size: u32,
        each: &mut impl FnMut(usize, u32) -> Result<usize>,
    ) -> Result<()> {
        let mut boxes = Boxes { rest: self.input };
        loop {
            let start = self.input.len() - boxes.rest.len();
            let Some((kind, fragment)) = boxes.next()? else {
                return Ok(());
            };
            if kind != *b"moof" {
                continue;
            }
            let mut tracks = Boxes { rest: fragment };
            let mut first = true;
            while let Some((kind, track)) = tracks.next()? {
                if kind != *b"traf" {
                    continue;
                }
                let header = need(track, &[b"tfhd"])?;
                let flags = u32_at(header, 0)?;
                let is_first = std::mem::replace(&mut first, false);
                if u32_at(header, 4)? != number {
                    continue;
                }
                let mut at = 8;
                let mut base = start;
                if flags & 1 != 0 {
                    base = usize::try_from(u64_at(header, at)?).unwrap_or(usize::MAX);
                    at += 8;
                } else if !is_first && flags & 0x2_0000 == 0 {
                    // It would start where the track before it ends.
                    return Err(Error::UnsupportedFeature("mp4: fragment without a place"));
                }
                if flags & 2 != 0 {
                    if u32_at(header, at)? != 1 {
                        return Err(SEVERAL_DESCRIPTIONS);
                    }
                    at += 4;
                }
                at += if flags & 8 != 0 { 4 } else { 0 };
                let size = match flags & 0x10 {
                    0 => default_size,
                    _ => u32_at(header, at)?,
                };
                let mut next = base;
                let mut runs = Boxes { rest: track };
                while let Some((kind, run)) = runs.next()? {
                    if kind == *b"trun" {
                        next = run_packets(run, base, next, size, each)?;
                    }
                }
            }
        }
    }

    /// The parts of `frames` decoded frames that the edit list plays, at
    /// `rate` frames per second.
    pub(crate) fn played(&self, frames: u64, rate: u32) -> Result<Vec<Range<u64>>> {
        let mut played = Vec::new();
        let Some(list) = self.edits else {
            played.push(0..frames);
            return Ok(played);
        };
        let scale = |ticks: u64, timescale: u32| {
            let (rate, timescale) = (u128::from(rate), u128::from(timescale));
            let scaled = (u128::from(ticks) * rate + timescale / 2) / timescale;
            u64::try_from(scaled).unwrap_or(u64::MAX)
        };
        // One tick of the movie's clock, rounded up.
        let tick = u64::from(rate.div_ceil(self.movie_timescale));
        let mut add = |duration: u64, start: Option<u64>, speed: u32| {
            // An empty edit is a gap.
            let Some(start) = start else {
                return Ok(());
            };
            if speed != 1 << 16 {
                return Err(Error::UnsupportedFeature(
                    "mp4: edit played at another speed",
                ));
            }
            let start = scale(start, self.timescale).min(frames);
            let end = start.saturating_add(scale(duration, self.movie_timescale));
            // A duration of 0 is an unknown one.
            let whole = duration == 0 || end.saturating_add(tick) >= frames;
            played.push(start..if whole { frames } else { end });
            Ok(())
        };
        if list.first() == Some(&1) {
            for edit in table::<20>(list)? {
                let start = u64_at(edit, 8)?;
                add(
                    u64_at(edit, 0)?,
                    (start != u64::MAX).then_some(start),
                    u32_at(edit, 16)?,
                )?;
            }
        } else {
            for edit in table::<12>(list)? {
                let start = u32_at(edit, 4)?;
                let start = (start != u32::MAX).then_some(u64::from(start));
                add(u64::from(u32_at(edit, 0)?), start, u32_at(edit, 8)?)?;
            }
        }
        Ok(played)
    }
}

/// The size of a packet of track `number` when its fragment has none.
fn default_size(defaults: &[u8], number: u32) -> Result<u32> {
    let mut boxes = Boxes { rest: defaults };
    while let Some((kind, body)) = boxes.next()? {
        if kind == *b"trex" && u32_at(body, 4)? == number {
            return u32_at(body, 16);
        }
    }
    Ok(0)
}

/// Calls `each` for the packets of a `trun` box, which start at `next` or
/// where it says, counted from `base`. Returns where they end.
fn run_packets(
    run: &[u8],
    base: usize,
    mut next: usize,
    size: u32,
    each: &mut impl FnMut(usize, u32) -> Result<usize>,
) -> Result<usize> {
    let (flags, count) = (u32_at(run, 0)?, u32_at(run, 4)? as usize);
    let mut at = 8;
    if flags & 1 != 0 {
        next = base.saturating_add_signed(u32_at(run, at)? as i32 as isize);
        at += 4;
    }
    at += if flags & 4 != 0 { 4 } else { 0 };
    // A duration, a size, flags and a time offset, each only if a flag is set.
    let fields = (flags & 0xF00).count_ones() as usize;
    let place = if flags & 0x100 != 0 { 4 } else { 0 };
    if flags & 0x200 == 0 && size == 0 && count > 0 {
        return Err(Error::Corrupt("mp4: packets without a size"));
    }
    for i in 0..count {
        let size = match flags & 0x200 {
            0 => size,
            _ => u32_at(run, at + i * fields * 4 + place)?,
        };
        next = each(next, size)?;
    }
    Ok(next)
}

/// `samples` of `channels` channels, only the `played` frames.
pub(crate) fn cut<T: Copy>(
    mut samples: Vec<T>,
    channels: usize,
    played: &[Range<u64>],
    limits: &Limits,
) -> Result<Vec<T>> {
    let range = |part: &Range<u64>| part.start as usize * channels..part.end as usize * channels;
    if let [part] = played {
        let part = range(part);
        samples.truncate(part.end);
        samples.drain(..part.start);
        return Ok(samples);
    }
    let mut total = 0u64;
    for part in played {
        total = total.saturating_add((part.end - part.start) * channels as u64);
        limits.check_audio_samples(total)?;
    }
    let mut out = Vec::with_capacity(total as usize);
    for part in played {
        out.extend_from_slice(&samples[range(part)]);
    }
    Ok(out)
}
