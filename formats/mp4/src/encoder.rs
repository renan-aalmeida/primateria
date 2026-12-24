//! The M4A file around the ALAC packets.

use primateria_core::{EncodeOptions, Encoder, Error, Limits, Object, Result, Samples};

use crate::alac_encoder::{settings, AlacEncoder, FRAMES};
use crate::tags;

/// Packets in a chunk: about a second at 44.1 kHz.
const CHUNK: usize = 10;
/// The identity, for a picture there is none of.
const MATRIX: [u32; 9] = [1 << 16, 0, 0, 0, 1 << 16, 0, 0, 0, 1 << 30];

#[derive(Debug, Default, Clone, Copy)]
pub struct M4aEncoder;

impl Encoder for M4aEncoder {
    /// Writes ALAC of 16 bits for `I16` and `U8` (which ALAC has no depth
    /// for; the samples keep their value), 24 for `I24` and 32 for `I32`.
    /// The output is deterministic: it has no dates and no encoder's name.
    ///
    /// Errors: `ClassMismatch` for a non-audio object;
    /// `WouldLoseData("alac: float samples")` for `F32`;
    /// `UnsupportedFeature("alac: more than 8 channels")`; the
    /// `check_audio_samples` error of `Limits::default()`, so every file
    /// written is one our decoder opens with default limits; and, since the
    /// buffer's fields are public, the `Corrupt` errors of
    /// `AudioBuffer::new`.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let audio = obj.audio()?;
        let buffer = &audio.buffer;
        let channels = usize::from(buffer.channels);
        if buffer.sample_rate == 0 {
            return Err(Error::Corrupt("audio: zero sample rate"));
        }
        if channels == 0 {
            return Err(Error::Corrupt("audio: zero channels"));
        }
        if buffer.samples.len() % channels != 0 {
            return Err(Error::Corrupt("audio: samples not a multiple of channels"));
        }
        if channels > 8 {
            return Err(Error::UnsupportedFeature("alac: more than 8 channels"));
        }
        Limits::default().check_audio_samples(buffer.samples.len() as u64)?;
        let rate = buffer.sample_rate;
        let tags = &tags::write(&audio.meta.tags);
        match &buffer.samples {
            Samples::U8(s) => Ok(file(tags, rate, channels, 16, s, |v| {
                (i32::from(v) - 128) << 8
            })),
            Samples::I16(s) => Ok(file(tags, rate, channels, 16, s, i32::from)),
            Samples::I24(s) => {
                if s.iter().any(|v| !(-(1 << 23)..1 << 23).contains(v)) {
                    return Err(Error::Corrupt("audio: 24-bit sample out of range"));
                }
                Ok(file(tags, rate, channels, 24, s, |v| v))
            }
            Samples::I32(s) => Ok(file(tags, rate, channels, 32, s, |v| v)),
            Samples::F32(_) => Err(Error::WouldLoseData("alac: float samples")),
            _ => Err(Error::UnsupportedFeature("alac: sample format")),
        }
    }
}

/// An M4A of interleaved `samples`, with `tags` as `tags::write` gives them.
fn file<T: Copy>(
    tags: &[u8],
    rate: u32,
    channels: usize,
    bits: u32,
    samples: &[T],
    sample: impl Fn(T) -> i32,
) -> Vec<u8> {
    let mut alac = AlacEncoder::new(bits, channels);
    let mut data = Vec::new();
    let mut sizes = Vec::new();
    let mut buffers = vec![Vec::with_capacity(FRAMES); channels];
    for packet in samples.chunks(FRAMES * channels) {
        for (c, buffer) in buffers.iter_mut().enumerate() {
            buffer.clear();
            buffer.extend(packet[c..].iter().step_by(channels).map(|&v| sample(v)));
        }
        let bytes = alac.encode(&buffers);
        sizes.push(bytes.len() as u32);
        data.extend(bytes);
    }
    // At most 2^28 samples of 4 bytes, so every number in the file fits a
    // `u32`.
    let frames = (samples.len() / channels) as u32;
    wrap(tags, rate, channels, bits, frames, &sizes, &data)
}

/// The M4A of ALAC packets of `sizes`, back to back in `data`.
pub(crate) fn wrap(
    tags: &[u8],
    rate: u32,
    channels: usize,
    bits: u32,
    frames: u32,
    sizes: &[u32],
    data: &[u8],
) -> Vec<u8> {
    let per_second = match frames {
        0 => 0,
        _ => data.len() as u64 * 8 * u64::from(rate) / u64::from(frames),
    };
    let largest = sizes.iter().max().copied().unwrap_or(0);
    let per_second = u32::try_from(per_second).unwrap_or(u32::MAX);
    let settings = settings(rate, channels, bits, largest, per_second);
    let entry = sample_entry(rate, channels as u16, bits as u16, &settings);

    let ftyp = atom(b"ftyp", &[b"M4A \0\0\0\0M4A mp42isom"]);
    // As long wherever the packets start.
    let len = movie(tags, rate, frames, &entry, sizes, 0).len();
    let start = (ftyp.len() + len + 8) as u32;
    let moov = movie(tags, rate, frames, &entry, sizes, start);
    let mut out = [ftyp, moov].concat();
    out.reserve_exact(8 + data.len());
    out.extend((8 + data.len() as u32).to_be_bytes());
    out.extend(b"mdat");
    out.extend(data);
    out
}

pub(crate) fn atom(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let content = parts.concat();
    let size = 8 + content.len() as u32;
    [&size.to_be_bytes()[..], kind, &content].concat()
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// The `alac` sample entry.
fn sample_entry(rate: u32, channels: u16, bits: u16, settings: &[u8]) -> Vec<u8> {
    // A rate past 16 bits is only in ALAC's settings.
    let rate = if rate > 0xFFFF { 0 } else { rate << 16 };
    let shape = u32::from(channels) << 16 | u32::from(bits);
    let fields = words(&[0, 1, 0, 0, shape, 0, rate]);
    atom(b"alac", &[&fields, &atom(b"alac", &[&[0; 4], settings])])
}

/// The `moov` box: `frames` frames in packets of `sizes`, the first at
/// `start`.
fn movie(tags: &[u8], rate: u32, frames: u32, entry: &[u8], sizes: &[u32], start: u32) -> Vec<u8> {
    let packets = sizes.len() as u32;
    let mut times = Vec::new();
    match frames % FRAMES as u32 {
        0 => times.extend([packets, FRAMES as u32]),
        last if packets == 1 => times.extend([1, last]),
        last => times.extend([packets - 1, FRAMES as u32, 1, last]),
    }
    let (chunks, last) = (sizes.len() / CHUNK, sizes.len() % CHUNK);
    let mut runs = Vec::new();
    if chunks > 0 {
        runs.extend([1, CHUNK as u32, 1]);
    }
    if last > 0 {
        runs.extend([chunks as u32 + 1, last as u32, 1]);
    }
    let mut at = start;
    let mut offsets = Vec::new();
    for chunk in sizes.chunks(CHUNK) {
        offsets.push(at);
        at += chunk.iter().sum::<u32>();
    }
    if packets == 0 {
        times.clear();
    }
    let table = |kind, head: &[u32], columns: u32, values: &[u32]| {
        let count = values.len() as u32 / columns;
        atom(kind, &[&words(head), &words(&[count]), &words(values)])
    };

    let samples = atom(
        b"stbl",
        &[
            &atom(b"stsd", &[&words(&[0, 1]), entry]),
            &table(b"stts", &[0], 2, &times),
            &table(b"stsc", &[0], 3, &runs),
            &table(b"stsz", &[0, 0], 1, sizes),
            &table(b"stco", &[0], 1, &offsets),
        ],
    );
    // The data is in this file.
    let reference = atom(b"dref", &[&words(&[0, 1]), &atom(b"url ", &[&words(&[1])])]);
    let information = atom(
        b"minf",
        &[
            &atom(b"smhd", &[&[0; 8]]),
            &atom(b"dinf", &[&reference]),
            &samples,
        ],
    );
    let media = atom(
        b"mdia",
        &[
            // No language.
            &atom(b"mdhd", &[&words(&[0, 0, 0, rate, frames, 0x55C4_0000])]),
            &atom(b"hdlr", &[&[0; 8], b"soun", &[0; 13]]),
            &information,
        ],
    );
    // Enabled and played, at full volume.
    let track_header = [
        &words(&[3, 0, 0, 1, 0, frames, 0, 0, 0, 1 << 24]),
        &words(&MATRIX),
        &[0; 8][..],
    ];
    let track = atom(b"trak", &[&atom(b"tkhd", &track_header), &media]);
    let movie_header = [
        &words(&[0, 0, 0, rate, frames, 1 << 16, 1 << 24, 0, 0])[..],
        &words(&MATRIX),
        &[0; 24],
        // The next track's number.
        &words(&[2]),
    ];
    atom(b"moov", &[&atom(b"mvhd", &movie_header), &track, tags])
}
