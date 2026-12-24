//! The Vorbis decoder: headers, audio packets, overlap-add, ffmpeg's sample
//! count, the channel reorder and the conversion to i16.

use primateria_core::mdct::{overlap, Imdct};
use primateria_core::ogg::{demux, Packet, Page, Stream};
use primateria_core::{
    tags, Audio, AudioBuffer, DecodeContext, Decoder, Error, Limits, Object, Result, Samples,
};

use crate::bits::{ilog, BitReader};
use crate::header::{check_comment, parse_ident, parse_setup, Ident, Setup};
use crate::mapping::decouple;
use crate::window::slope;

/// `REORDER[n - 3][j]` is the Vorbis channel written to output channel `j`
/// for n = 3..=8 channels, from the Vorbis order (spec 4.3.9) to the
/// WAV/SMPTE one. It is the inverse of ffmpeg's
/// `ff_vorbis_channel_layout_offsets`, so the order matches `ffmpeg -f
/// s16le`. Other channel counts keep the stream order.
pub(crate) const REORDER: [&[usize]; 6] = [
    &[0, 2, 1],                // L C R → L R C
    &[0, 1, 2, 3],             // FL FR RL RR → FL FR BL BR
    &[0, 2, 1, 3, 4],          // FL C FR RL RR → FL FR C BL BR
    &[0, 2, 1, 5, 3, 4],       // FL C FR RL RR LFE → FL FR C LFE BL BR
    &[0, 2, 1, 6, 5, 3, 4],    // FL C FR SL SR RC LFE → FL FR C LFE BC SL SR
    &[0, 2, 1, 7, 5, 6, 3, 4], // FL C FR SL SR RL RR LFE → FL FR C LFE BL BR SL SR
];

/// Decodes the first logical bitstream of an Ogg Vorbis file into
/// interleaved `Samples::I16`, in WAV channel order.
///
/// The sample count matches `ffmpeg -i x.ogg -f s16le`; see
/// `output_frames` for the rule. Samples are scaled by 32768, rounded half
/// away from zero and clipped: the one lossy step the plan allows.
///
/// Errors: core's `check_input_len` and `check_audio_samples` ones, checked
/// before the output is allocated; the Ogg errors of `demux`; the header
/// errors of `parse_ident`, `check_comment` and `parse_setup`, among them
/// `UnsupportedFeature("vorbis: floor 0")`; `Corrupt("vorbis: non-audio
/// packet after the headers")`; `Corrupt("vorbis: bad mode number")`. An audio
/// packet that ends early decodes as silence past its end, per the spec.
#[derive(Debug, Default, Clone, Copy)]
pub struct VorbisDecoder;

impl Decoder for VorbisDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let stream = demux(input)?;
        // Real setups declare far fewer codebook entries than the file has bits.
        let buffer = decode_stream(&stream, input.len() as u64 * 8, limits)?;
        let mut audio = Audio::new(buffer);
        // After the type and signature that `check_comment` saw.
        let comment = stream.packets.get(1).and_then(|p| p.data.get(7..));
        audio.meta.tags = tags::from_vorbis(comment.unwrap_or_default());
        Ok(Object::Audio(audio))
    }
}

/// Decodes demuxed packets; `budget` bounds the codebook entries.
fn decode_stream(stream: &Stream, budget: u64, limits: &Limits) -> Result<AudioBuffer> {
    let header = |i: usize| stream.packets.get(i).map_or(&[][..], |p| p.data.as_slice());
    let ident = parse_ident(header(0))?;
    check_comment(header(1))?;
    let setup = parse_setup(header(2), &ident, budget)?;
    let audio = stream
        .packets
        .get(3..)
        .unwrap_or_default()
        .iter()
        .filter(|p| !p.data.is_empty())
        .map(|p| Ok((p, block_header(&setup, &p.data)?)))
        .collect::<Result<Vec<_>>>()?;
    let frames = output_frames(ident.blocksizes, &stream.pages, &audio);
    let channels = ident.channels;
    limits.check_audio_samples(frames.saturating_mul(channels as u64))?;
    let total = frames as usize * channels;
    let order: Vec<usize> = match channels {
        3..=8 => REORDER[channels - 3].to_vec(),
        _ => (0..channels).collect(),
    };
    let mut synth = Synth::new(&ident, &setup);
    let mut out = Vec::with_capacity(total);
    for (packet, _) in &audio {
        let Some(len) = synth.block(&packet.data) else {
            continue;
        };
        for i in 0..len {
            if out.len() == total {
                break;
            }
            out.extend(order.iter().map(|&ch| to_i16(synth.frame[ch][i])));
        }
    }
    AudioBuffer::new(ident.sample_rate, channels as u16, Samples::I16(out))
}

/// What the first bits of an audio packet say.
#[derive(Debug, Clone, Copy)]
struct BlockHeader {
    long: bool,
    /// The previous-window flag of a long block; false for a short one.
    previous_long: bool,
}

fn block_header(setup: &Setup, data: &[u8]) -> Result<BlockHeader> {
    let mut r = BitReader::new(data);
    if r.read(1) != Some(0) {
        return Err(Error::Corrupt("vorbis: non-audio packet after the headers"));
    }
    // At most 1 + 6 bits: always inside the packet's first byte.
    let mode = r.read(ilog(setup.modes.len() as u32 - 1)).unwrap_or(0) as usize;
    let long = setup
        .modes
        .get(mode)
        .ok_or(Error::Corrupt("vorbis: bad mode number"))?
        .long;
    Ok(BlockHeader {
        long,
        previous_long: long && r.bit().unwrap_or(false),
    })
}

/// Samples per channel of the output: what `ffmpeg -i x.ogg -f s16le` (6.0)
/// gives.
///
/// Every audio packet after the first returns `(previous + current) / 4`
/// samples, the block sizes of the packet before and of this one; the first
/// returns none (spec 4.3.8). There is no start trim: ffmpeg turns a first
/// granule position smaller than the packets' output into negative
/// timestamps only, and keeps those samples.
///
/// The end trim is ffmpeg's (libavformat/oggparsevorbis.c, then
/// libavcodec/decode.c), applied only when the last packet ends on an EOS
/// page:
/// - `skip = base + (durations of the packets ending on that page) -
///   granule`, where `base` is the granule position of the page the packet
///   before them ended on, or 0 when there is none;
/// - a duration there is the one above, except that the stream's first
///   packet counts `(previous + current) / 4` too, with `previous` from its
///   window flag (short for a short block), as ffmpeg's packet parser does;
/// - the last packet's samples lose `skip` from their end, only if `0 < skip
///   <= ` their count. A larger `skip` trims nothing.
///
/// So when all the audio is in one EOS page, ffmpeg drops the first packet's
/// nominal duration from the end on top of the padding, and a stream shorter
/// than its last packet's trim keeps its padding.
fn output_frames(blocksizes: [usize; 2], pages: &[Page], audio: &[(&Packet, BlockHeader)]) -> u64 {
    let size = |long: bool| blocksizes[usize::from(long)] as i128;
    let returned = |i: usize| match i {
        0 => 0,
        _ => (size(audio[i - 1].1.long) + size(audio[i].1.long)) / 4,
    };
    let total: i128 = (0..audio.len()).map(returned).sum();
    let Some(last) = audio.len().checked_sub(1) else {
        return 0;
    };
    let page = audio[last].0.page;
    if !pages[page].eos {
        return total as u64;
    }
    let first = audio
        .iter()
        .position(|(p, _)| p.page == page)
        .unwrap_or(last);
    let base = match first {
        0 => 0,
        _ => i128::from(pages[audio[first - 1].0.page].granule),
    };
    let parsed = |i: usize| match i {
        0 => (size(audio[0].1.previous_long) + size(audio[0].1.long)) / 4,
        _ => returned(i),
    };
    let skip = base + (first..=last).map(parsed).sum::<i128>() - i128::from(pages[page].granule);
    if skip > 0 && skip <= returned(last) {
        (total - skip) as u64
    } else {
        total as u64
    }
}

/// Scales by 32768, rounds half away from zero and clips; NaN gives 0. It
/// truncates and tests the exact fraction: `round()` is a libm call on x86-64
/// without SSE4.1. Clamping first is the same as clamping the rounded value.
fn to_i16(sample: f32) -> i16 {
    let y = (sample * 32768.0).clamp(-32768.0, 32767.0);
    let t = y as i32;
    let frac = y - t as f32; // exact for |y| <= 32768; NaN stays NaN and t is 0
    (t + i32::from(frac >= 0.5) - i32::from(frac <= -0.5)) as i16
}

/// The per-stream decoding state: transforms, windows and the buffers of
/// the block being decoded and of the previous block's right half.
struct Synth<'a> {
    ident: &'a Ident,
    setup: &'a Setup,
    imdct: [Imdct; 2],
    slopes: [Vec<f32>; 2],
    spectra: Vec<Vec<f32>>,
    pcm: Vec<Vec<f32>>,
    floor: Vec<f32>,
    /// The previous block's right half per channel, once there is one.
    saved: Vec<Vec<f32>>,
    previous: Option<bool>,
    /// The samples returned by the last block, per channel.
    frame: Vec<Vec<f32>>,
}

impl<'a> Synth<'a> {
    fn new(ident: &'a Ident, setup: &'a Setup) -> Self {
        let [short, long] = ident.blocksizes;
        let per_channel = |len: usize| vec![vec![0.0; len]; ident.channels];
        Synth {
            ident,
            setup,
            imdct: [Imdct::new(short), Imdct::new(long)],
            slopes: [slope(short / 2), slope(long / 2)],
            spectra: per_channel(long / 2),
            pcm: per_channel(long),
            floor: vec![0.0; long / 2],
            saved: per_channel(long / 2),
            previous: None,
            frame: per_channel(long / 2),
        }
    }

    /// Decodes one audio packet whose header `block_header` accepted, and
    /// gives how many samples per channel it put in `frame`: `None` for the
    /// first packet, which only primes the overlap.
    fn block(&mut self, data: &[u8]) -> Option<usize> {
        let setup = self.setup;
        let channels = self.ident.channels;
        let r = &mut BitReader::new(data);
        r.read(1);
        let mode = r.read(ilog(setup.modes.len() as u32 - 1)).unwrap_or(0) as usize;
        let mode = &setup.modes[mode];
        let long = mode.long;
        if long {
            // The window flags: the block sizes themselves decide the window.
            r.read(2);
        }
        let n = self.ident.blocksizes[usize::from(long)];
        let half = n / 2;
        let mapping = &setup.mappings[mode.mapping];
        let floors: Vec<_> = (0..channels)
            .map(|ch| setup.floors[mapping.submaps[mapping.mux[ch]].0].decode(r, &setup.codebooks))
            .collect();
        let mut no_residue: Vec<bool> = floors.iter().map(Option::is_none).collect();
        for &(m, a) in &mapping.coupling {
            if !no_residue[m] || !no_residue[a] {
                no_residue[m] = false;
                no_residue[a] = false;
            }
        }
        for spectrum in &mut self.spectra {
            spectrum[..half].fill(0.0);
        }
        for (submap, &(_, residue)) in mapping.submaps.iter().enumerate() {
            let members: Vec<usize> = (0..channels)
                .filter(|&ch| mapping.mux[ch] == submap)
                .collect();
            let skip: Vec<bool> = members.iter().map(|&ch| no_residue[ch]).collect();
            let mut vectors: Vec<&mut [f32]> = self
                .spectra
                .iter_mut()
                .enumerate()
                .filter(|(ch, _)| mapping.mux[*ch] == submap)
                .map(|(_, s)| &mut s[..half])
                .collect();
            if !vectors.is_empty() {
                setup.residues[residue].decode(r, &setup.codebooks, &mut vectors, &skip);
            }
        }
        for &(m, a) in mapping.coupling.iter().rev() {
            let (magnitude, angle) = pair(&mut self.spectra, m, a);
            decouple(&mut magnitude[..half], &mut angle[..half]);
        }
        for (ch, ys) in floors.iter().enumerate() {
            let spectrum = &mut self.spectra[ch][..half];
            match ys {
                None => spectrum.fill(0.0),
                Some(ys) => {
                    let floor = &mut self.floor[..half];
                    setup.floors[mapping.submaps[mapping.mux[ch]].0].render(ys, floor);
                    for (s, f) in spectrum.iter_mut().zip(floor.iter()) {
                        *s *= f;
                    }
                }
            }
            self.imdct[usize::from(long)].inverse(spectrum, &mut self.pcm[ch][..n]);
        }
        let returned = self.previous.map(|previous_long| {
            let previous_half = self.ident.blocksizes[usize::from(previous_long)] / 2;
            let slope = &self.slopes[usize::from(previous_long && long)];
            let len = previous_half / 2 + half / 2;
            for ch in 0..channels {
                overlap(
                    &self.saved[ch][..previous_half],
                    &self.pcm[ch][..half],
                    slope,
                    &mut self.frame[ch][..len],
                );
            }
            len
        });
        for ch in 0..channels {
            self.saved[ch][..half].copy_from_slice(&self.pcm[ch][half..n]);
        }
        self.previous = Some(long);
        returned
    }
}

/// Mutable access to two distinct channels.
fn pair(v: &mut [Vec<f32>], a: usize, b: usize) -> (&mut Vec<f32>, &mut Vec<f32>) {
    if a < b {
        let (low, high) = v.split_at_mut(b);
        (&mut low[a], &mut high[0])
    } else {
        let (low, high) = v.split_at_mut(a);
        (&mut high[0], &mut low[b])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        let path = format!(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
            name
        );
        std::fs::read(path).expect("read fixture")
    }

    #[test]
    fn truncated_audio_packets_decode_with_the_same_length() {
        // Per the spec, a packet that ends early decodes what it has; the
        // rest of the block is silence. The sample count does not change.
        let file = fixture("vorbis-stereo44-q3.ogg");
        let full = decode_stream(&demux(&file).unwrap(), u64::MAX, &Limits::default()).unwrap();
        let packets = demux(&file).unwrap().packets.len();
        for k in 3..packets {
            let len = demux(&file).unwrap().packets[k].data.len();
            for keep in [1, len / 2, len - 1] {
                let mut stream = demux(&file).unwrap();
                stream.packets[k].data.truncate(keep);
                let buffer = decode_stream(&stream, u64::MAX, &Limits::default()).unwrap();
                assert_eq!(buffer.frames(), full.frames(), "packet {k} cut to {keep}");
            }
        }
    }

    #[test]
    fn the_transient_fixture_switches_block_sizes() {
        let stream = demux(&fixture("vorbis-transient.ogg")).unwrap();
        let ident = parse_ident(&stream.packets[0].data).unwrap();
        let setup = parse_setup(&stream.packets[2].data, &ident, u64::MAX).unwrap();
        let long: Vec<bool> = stream.packets[3..]
            .iter()
            .map(|p| block_header(&setup, &p.data).unwrap().long)
            .collect();
        assert!(long.iter().skip(1).any(|&l| !l), "short blocks");
        assert!(long.iter().any(|&l| l), "long blocks");
    }

    #[test]
    fn reorder_tables_are_permutations_matching_ffmpeg() {
        // ffmpeg's ff_vorbis_channel_layout_offsets: Vorbis channel i goes to
        // output channel OFFSETS[n - 3][i].
        const OFFSETS: [&[usize]; 6] = [
            &[0, 2, 1],
            &[0, 1, 2, 3],
            &[0, 2, 1, 3, 4],
            &[0, 2, 1, 4, 5, 3],
            &[0, 2, 1, 5, 6, 4, 3],
            &[0, 2, 1, 6, 7, 4, 5, 3],
        ];
        for (map, offsets) in REORDER.iter().zip(OFFSETS) {
            for (vorbis, &output) in offsets.iter().enumerate() {
                assert_eq!(map[output], vorbis, "{map:?}");
            }
        }
    }

    #[test]
    fn rounds_half_away_from_zero_and_clips() {
        let lsb = 1.0 / 32768.0;
        assert_eq!(to_i16(0.5 * lsb), 1);
        assert_eq!(to_i16(-0.5 * lsb), -1);
        assert_eq!(to_i16(0.49 * lsb), 0);
        assert_eq!(to_i16(1.0), 32767);
        assert_eq!(to_i16(-1.0), -32768);
        assert_eq!(to_i16(-2.0), -32768);
        assert_eq!(to_i16(f32::NAN), 0);
    }

    #[test]
    fn matches_round_on_edges_and_a_dense_sweep() {
        let old = |x: f32| (x * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
        let tiny = f32::from_bits(1);
        let edges = [
            f32::NAN,
            -f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.0,
            -0.0,
            tiny,
            -tiny,
        ];
        let edges = edges
            .into_iter()
            .chain([f32::MAX, f32::MIN, f32::MIN_POSITIVE, 1e10, -1e10]);
        // Every multiple of 1/64 in [-40000, 40000] after scaling, so every .5, and its neighbours.
        let sweep = (-40000 * 64..=40000 * 64).map(|k| k as f32 / 64.0 / 32768.0);
        let sweep = sweep.flat_map(|x| [x, x.next_up(), x.next_down()]);
        for x in edges.chain(sweep) {
            assert_eq!(to_i16(x), old(x), "{x:e}");
        }
    }
}
