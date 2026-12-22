//! Speed rows for the audio class: decode against symphonia (and hound for
//! WAV), encode against hound (WAV) and flacenc (FLAC). libsndfile is
//! measured by `py/soundfile_bench.py`, and is the only one to read Opus.
//!
//! Every library ends with interleaved 16-bit samples in memory (decode) or
//! starts from them (encode), and every case checks the samples first.

use std::io::Cursor;

use flacenc::error::Verify;
use primateria::{Audio, AudioBuffer, EncodeOptions, FormatId, Limits, Object, Registry, Samples};
use symphonia::core::audio::conv::ConvertibleSample;
use symphonia::core::errors::Result as SymResult;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::TrackType;
use symphonia::core::io::MediaSourceStream;

use crate::{measure, read_input, Measurement, Row};

const INPUT: &str = "music";
/// File suffix in `inputs/audio/` and Primateria format.
const FILES: [(&str, FormatId); 9] = [
    ("wav", FormatId::Wav),
    ("aiff", FormatId::Aiff),
    ("flac", FormatId::Flac),
    ("mp3", FormatId::Mp3),
    ("ogg", FormatId::Vorbis),
    ("m4a", FormatId::M4a),
    ("alac.m4a", FormatId::M4a),
    ("aac", FormatId::Aac),
    ("opus", FormatId::Opus),
];

/// Measures every audio case; `quick` only checks that the code runs.
pub fn run(quick: bool) -> Vec<Row> {
    let reg = primateria::registry();
    let mut rows = Vec::new();
    let mut source = None;

    for (suffix, id) in FILES {
        let bytes = read_input(&format!("audio/{INPUT}.{suffix}"));
        // "alac.m4a" → input "music.alac", so both M4A files get their own row.
        let (input, ext) = match suffix.rsplit_once('.') {
            Some((kind, ext)) => (format!("{INPUT}.{kind}"), ext),
            None => (INPUT.to_string(), suffix),
        };
        let row = |lib: &str, work: usize, m: &Measurement| {
            let fmt = id.as_str();
            Row::new(
                "audio",
                fmt,
                "decode",
                &input,
                bytes.len(),
                work as u64,
                "samples",
                lib,
                m,
            )
        };
        let ours = match primateria_decode(&reg, &bytes, id) {
            Ok(buffer) => buffer,
            Err(e) => {
                eprintln!("audio decode {ext}: primateria failed: {e}; case skipped");
                continue;
            }
        };
        let Samples::I16(pcm) = &ours.samples else {
            eprintln!(
                "audio decode {ext}: primateria gave {} bits not 16; case skipped",
                ours.samples.bits()
            );
            continue;
        };
        if id == FormatId::Opus {
            let m = measure(quick, || {
                reg.decode_from(&bytes, id, &Limits::default()).unwrap()
            });
            let frames = pcm.len() / usize::from(ours.channels);
            let note = format!("primateria frames {frames} at {} Hz", ours.sample_rate);
            rows.push(row("primateria", pcm.len(), &m).note(note));
            continue;
        }
        let lossy =
            matches!(id, FormatId::Mp3 | FormatId::Vorbis | FormatId::Aac) || suffix == "m4a";
        let mut theirs: Vec<i16> = if lossy {
            let f = sym_decode::<f32>(&bytes, ext).expect("symphonia decode");
            f.into_iter().map(ffmpeg_i16).collect()
        } else {
            sym_decode::<i16>(&bytes, ext).expect("symphonia decode")
        };
        let samples = theirs.len();
        let mut note = String::new();
        if id == FormatId::M4a && samples > pcm.len() {
            // The file says how much silence the encoder put first.
            theirs.drain(..samples - pcm.len());
            note = format!(
                "; symphonia keeps {} samples of silence first",
                samples - pcm.len()
            );
        }
        note = if lossy {
            lossy_note(pcm, &theirs)
        } else {
            format!("{} vs symphonia", exact_note(pcm, &theirs))
        } + &note;

        let m = measure(quick, || {
            reg.decode_from(&bytes, id, &Limits::default()).unwrap()
        });
        rows.push(row("primateria", pcm.len(), &m).note(note));
        // Timed into i16 with symphonia's own conversion, like the others.
        let m = measure(quick, || sym_decode::<i16>(&bytes, ext).unwrap());
        rows.push(row("symphonia", samples, &m));

        if id == FormatId::Wav {
            let hound = hound_decode(&bytes);
            let note = format!("hound {} vs primateria", exact_note(&hound, pcm));
            let m = measure(quick, || hound_decode(&bytes));
            rows.push(row("hound", hound.len(), &m).note(note));
            source = Some((ours.sample_rate, ours.channels, pcm.clone()));
        }
    }

    match source {
        Some((rate, channels, pcm)) => rows.extend(encode_rows(&reg, quick, rate, channels, pcm)),
        None => eprintln!("audio encode: no primateria samples from music.wav; encode skipped"),
    }
    rows
}

/// WAV, FLAC and AIFF from the samples of music.wav; each library gets its
/// own copy, in the type its API takes.
fn encode_rows(reg: &Registry, quick: bool, rate: u32, channels: u16, pcm: Vec<i16>) -> Vec<Row> {
    let mut rows = Vec::new();
    let row = |fmt: &str, lib: &str, out: &[u8], m: &Measurement| {
        Row::new(
            "audio",
            fmt,
            "encode",
            INPUT,
            out.len(),
            pcm.len() as u64,
            "samples",
            lib,
            m,
        )
    };
    // Decoded with symphonia; with Primateria when symphonia cannot read the file
    // (flacenc's: STREAMINFO min block size counts the short last block).
    let round_trip = |out: &[u8], ext: &str, id: FormatId| match sym_decode::<i16>(out, ext) {
        Ok(back) => format!("round trip {}", exact_note(&back, &pcm)),
        Err(e) => match primateria_decode(reg, out, id).map(|b| b.samples) {
            Ok(Samples::I16(back)) => format!(
                "symphonia cannot read it ({e}); round trip {} with primateria",
                exact_note(&back, &pcm)
            ),
            _ => format!("round trip failed: symphonia {e}; primateria too"),
        },
    };

    let obj = Object::Audio(Audio::new(
        AudioBuffer::new(rate, channels, Samples::I16(pcm.clone())).expect("audio buffer"),
    ));
    let hound_pcm = pcm.clone();
    let flacenc_pcm: Vec<i32> = pcm.iter().map(|&s| i32::from(s)).collect();
    let mut config = flacenc::config::Encoder::default();
    // The harness rule is one thread for every library; flacenc's default is a thread pool.
    config.multithread = false;
    let config = config.into_verified().expect("flacenc config");
    let flacenc_out = flacenc_encode(&config, &flacenc_pcm, rate, channels);

    for (ext, id) in [
        ("wav", FormatId::Wav),
        ("flac", FormatId::Flac),
        ("aiff", FormatId::Aiff),
    ] {
        let fmt = id.as_str();
        let encoder = reg.encoder(id).expect("primateria encoder");
        let opts = EncodeOptions::default();
        match encoder.encode(&obj, &opts) {
            Ok(out) => {
                let mut note = format!("primateria {}", round_trip(&out, ext, id));
                if id == FormatId::Flac {
                    note += &format!("; size {} vs flacenc {}", out.len(), flacenc_out.len());
                }
                let m = measure(quick, || encoder.encode(&obj, &opts).unwrap());
                rows.push(row(fmt, "primateria", &out, &m).note(note));
            }
            Err(e) => eprintln!("audio encode {ext}: primateria failed: {e}; primateria row skipped"),
        }
        match id {
            FormatId::Wav => {
                let out = hound_encode(&hound_pcm, rate, channels);
                let m = measure(quick, || hound_encode(&hound_pcm, rate, channels));
                let note = format!("hound {}", round_trip(&out, ext, id));
                rows.push(row(fmt, "hound", &out, &m).note(note));
            }
            FormatId::Flac => {
                let m = measure(quick, || {
                    flacenc_encode(&config, &flacenc_pcm, rate, channels)
                });
                let note = format!("flacenc {}", round_trip(&flacenc_out, ext, id));
                rows.push(row(fmt, "flacenc", &flacenc_out, &m).note(note));
            }
            _ => {}
        }
    }
    rows
}

fn primateria_decode(reg: &Registry, bytes: &[u8], id: FormatId) -> primateria::Result<AudioBuffer> {
    match reg.decode_from(bytes, id, &Limits::default())? {
        Object::Audio(audio) => Ok(audio.buffer),
        _ => Err(primateria::Error::Corrupt("not audio")),
    }
}

/// The whole stream as interleaved samples, converted by symphonia to `S`.
fn sym_decode<S: ConvertibleSample>(bytes: &[u8], ext: &str) -> SymResult<Vec<S>> {
    let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(ext);
    let probe = symphonia::default::get_probe();
    let mut format = probe.probe(&hint, mss, Default::default(), Default::default())?;
    let track = format.default_track(TrackType::Audio).expect("audio track");
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .expect("audio params");
    let codecs = symphonia::default::get_codecs();
    let mut decoder = codecs.make_audio_decoder(params, &Default::default())?;
    let (mut out, mut chunk) = (Vec::new(), Vec::new());
    while let Some(packet) = format.next_packet()? {
        if packet.track_id == track_id {
            decoder.decode(&packet)?.copy_to_vec_interleaved(&mut chunk);
            out.extend_from_slice(&chunk);
        }
    }
    Ok(out)
}

fn hound_decode(bytes: &[u8]) -> Vec<i16> {
    let reader = hound::WavReader::new(Cursor::new(bytes)).expect("hound reader");
    reader
        .into_samples()
        .collect::<Result<_, _>>()
        .expect("hound samples")
}

fn hound_encode(pcm: &[i16], rate: u32, channels: u16) -> Vec<u8> {
    let spec = hound::WavSpec {
        channels,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut out = Cursor::new(Vec::new());
    let mut writer = hound::WavWriter::new(&mut out, spec).expect("hound writer");
    let mut samples = writer.get_i16_writer(pcm.len() as u32);
    for &s in pcm {
        samples.write_sample(s);
    }
    samples.flush().expect("hound flush");
    writer.finalize().expect("hound finalize");
    out.into_inner()
}

fn flacenc_encode(
    config: &flacenc::error::Verified<flacenc::config::Encoder>,
    pcm: &[i32],
    rate: u32,
    channels: u16,
) -> Vec<u8> {
    use flacenc::component::BitRepr;
    let source = flacenc::source::MemSource::from_samples(pcm, channels.into(), 16, rate as usize);
    let stream = flacenc::encode_with_fixed_block_size(config, source, config.block_size)
        .expect("flacenc encode");
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).expect("flacenc write");
    sink.into_inner()
}

/// Float to 16-bit the way ffmpeg's swresample does:
/// `av_clip_int16(lrintf(x * 32768))`, ties to even.
fn ffmpeg_i16(x: f32) -> i16 {
    (x * 32768.0).round_ties_even().clamp(-32768.0, 32767.0) as i16
}

/// Largest absolute difference over the samples both slices have.
fn max_diff(a: &[i16], b: &[i16]) -> u32 {
    let diff = |(&x, &y): (&i16, &i16)| (i32::from(x) - i32::from(y)).unsigned_abs();
    a.iter().zip(b).map(diff).max().unwrap_or(0)
}

fn exact_note(ours: &[i16], theirs: &[i16]) -> String {
    if ours == theirs {
        "exact".into()
    } else {
        let (d, a, b) = (max_diff(ours, theirs), ours.len(), theirs.len());
        format!("MISMATCH (max diff {d} LSB; samples {a} vs {b})")
    }
}

fn lossy_note(ours: &[i16], theirs: &[i16]) -> String {
    let counts = if ours.len() == theirs.len() {
        "sample counts match".to_string()
    } else {
        format!(
            "sample counts differ: primateria {} symphonia {}",
            ours.len(),
            theirs.len()
        )
    };
    format!(
        "max diff {} LSB vs symphonia; {counts}",
        max_diff(ours, theirs)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffmpeg_i16_rounds_ties_to_even_and_clips() {
        let lsb = 1.0 / 32768.0;
        assert_eq!(ffmpeg_i16(0.5 * lsb), 0);
        assert_eq!(ffmpeg_i16(1.5 * lsb), 2);
        assert_eq!(ffmpeg_i16(-2.5 * lsb), -2);
        assert_eq!(ffmpeg_i16(0.51 * lsb), 1);
        assert_eq!(ffmpeg_i16(1.0), 32767);
        assert_eq!(ffmpeg_i16(-1.5), -32768);
    }

    #[test]
    fn max_diff_spans_the_full_range_and_ignores_the_longer_tail() {
        assert_eq!(max_diff(&[i16::MIN, 0, 9], &[i16::MAX, 0]), 65535);
        assert_eq!(max_diff(&[], &[1]), 0);
    }
}
