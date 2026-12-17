//! Tests against ffmpeg 6.0 as the oracle, through committed files: each
//! `mp3-<name>.mp3` was encoded by ffmpeg (libmp3lame 3.100, or the Windows
//! Media Foundation encoder for the intensity-stereo one), and
//! `mp3-<name>.mp3.raw` is ffmpeg's own decode of it:
//!
//! ```text
//! ffmpeg -i mp3-<name>.mp3 -f s16le -acodec pcm_s16le mp3-<name>.mp3.raw
//! ```
//!
//! The commands are in `formats/mp3/fixtures.sh`.

use std::panic::catch_unwind;

use primateria_core::{
    Audio, Confidence, DecodeContext, Decoder, Error, Limits, Probe, Result, Samples,
};
use primateria_format_mp3::{Mp3Decoder, Mp3Probe};

/// Each fixture with its sample rate and channel count. The comment is the
/// SNR this decoder measured against ffmpeg's decode, `10 log10(sum ref^2
/// / sum (ref - ours)^2)`; the test requires 80 dB and the same sample
/// count.
const FIXTURES: [(&str, u32, u16); 13] = [
    ("mp3-cbr128-js-44k.mp3", 44_100, 2),    // 101.1 dB, M/S stereo
    ("mp3-vbr-q2-44k.mp3", 44_100, 2),       // 101.9 dB, Xing VBR
    ("mp3-mono64-48k.mp3", 48_000, 1),       // 103.3 dB
    ("mp3-mpeg2-22k.mp3", 22_050, 2),        // 100.3 dB, MPEG-2 M/S
    ("mp3-mpeg2-24k.mp3", 24_000, 1),        // 101.7 dB, MPEG-2
    ("mp3-mpeg25-8k.mp3", 8_000, 1),         // 98.7 dB, MPEG-2.5
    ("mp3-mpeg25-11k.mp3", 11_025, 2),       // 98.7 dB, MPEG-2.5 L/R + M/S
    ("mp3-short-blocks-44k.mp3", 44_100, 2), // 96.0 dB, short blocks
    ("mp3-stereo-plain-32k.mp3", 32_000, 2), // 101.1 dB, plain stereo
    ("mp3-mono-forced-44k.mp3", 44_100, 1),  // 101.7 dB
    ("mp3-id3v2-44k.mp3", 44_100, 1),        // 103.6 dB, ID3v2 + ID3v1
    ("mp3-noxing-44k.mp3", 44_100, 1),       // 103.4 dB, no tag frame
    ("mp3-intensity-44k.mp3", 44_100, 2),    // 103.8 dB, intensity stereo
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn decode_with(bytes: &[u8], limits: &Limits) -> Result<Audio> {
    let object = Mp3Decoder.decode(bytes, &DecodeContext::new(limits))?;
    Ok(object.as_audio().expect("audio object").clone())
}

fn decode(bytes: &[u8]) -> Result<Audio> {
    decode_with(bytes, &Limits::default())
}

fn samples(audio: &Audio) -> &[i16] {
    match &audio.buffer.samples {
        Samples::I16(s) => s,
        other => panic!("not I16: {other:?}"),
    }
}

fn reference(name: &str) -> Vec<i16> {
    fixture(&format!("{name}.raw"))
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect()
}

/// `Error` has no `PartialEq`; its message names the variant and detail.
fn assert_err(result: Result<Audio>, want: Error) {
    match result {
        Ok(_) => panic!("decoded, wanted {want}"),
        Err(err) => assert_eq!(err.to_string(), want.to_string()),
    }
}

fn snr(reference: &[i16], ours: &[i16]) -> f64 {
    let (mut signal, mut noise) = (0f64, 0f64);
    for (&r, &o) in reference.iter().zip(ours) {
        signal += f64::from(r) * f64::from(r);
        noise += (f64::from(r) - f64::from(o)).powi(2);
    }
    10.0 * (signal / noise).log10()
}

#[test]
fn decodes_every_fixture_like_ffmpeg() {
    let mut report = String::new();
    let mut worst = f64::INFINITY;
    for (name, rate, channels) in FIXTURES {
        let audio = decode(&fixture(name)).unwrap_or_else(|err| panic!("{name}: {err}"));
        assert_eq!(audio.buffer.sample_rate, rate, "{name}");
        assert_eq!(audio.buffer.channels, channels, "{name}");
        let (ours, want) = (samples(&audio), reference(name));
        assert_eq!(ours.len(), want.len(), "{name}: sample count");
        let db = snr(&want, ours);
        report.push_str(&format!("{name}: {db:.1} dB\n"));
        worst = worst.min(db);
    }
    eprintln!("{report}");
    assert!(worst >= 80.0, "below 80 dB:\n{report}");
}

#[test]
fn probes_mp3_fixtures_certain_and_everything_else_no() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures");
    let mut others = 0;
    for entry in std::fs::read_dir(dir).expect("fixtures dir") {
        let path = entry.expect("entry").path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let want = if name.starts_with("mp3-") && name.ends_with(".mp3") {
            Confidence::Certain
        } else {
            others += 1;
            Confidence::No
        };
        let bytes = std::fs::read(&path).expect("read");
        assert_eq!(Mp3Probe.probe(&bytes), want, "{name}");
    }
    // PNG, QOI, TGA, the other formats and the raw PCM references.
    assert!(others > 50, "only {others} non-MP3 fixtures");
    // One frame header and no room for a second: weak.
    let cbr = fixture("mp3-cbr128-js-44k.mp3");
    assert_eq!(Mp3Probe.probe(&cbr[..400]), Confidence::Weak);
    assert_eq!(Mp3Probe.probe(&cbr[1..]), Confidence::No);
}

#[test]
fn layer_i_ii_and_free_format_are_unsupported() {
    assert_err(
        decode(&fixture("mp3-layer2.mp2")),
        Error::UnsupportedFeature("mp3: Layer I/II"),
    );
    let mut free = Vec::new();
    for _ in 0..3 {
        free.extend_from_slice(&[0xFF, 0xFB, 0x00, 0x64]);
        free.extend_from_slice(&[0; 400]);
    }
    assert_err(
        decode(&free),
        Error::UnsupportedFeature("mp3: free-format bitrate"),
    );
}

#[test]
fn a_new_rate_or_channel_count_mid_stream_is_unsupported() {
    let mut rate = fixture("mp3-cbr128-js-44k.mp3");
    rate.extend_from_slice(&fixture("mp3-stereo-plain-32k.mp3"));
    assert_err(
        decode(&rate),
        Error::UnsupportedFeature("mp3: sample rate change"),
    );
    let mut channels = fixture("mp3-cbr128-js-44k.mp3");
    channels.extend_from_slice(&fixture("mp3-mono-forced-44k.mp3"));
    assert_err(
        decode(&channels),
        Error::UnsupportedFeature("mp3: channel count change"),
    );
}

#[test]
fn not_mp3_is_corrupt() {
    for input in [&b""[..], b"not an mp3 at all", &[0xFF; 64]] {
        assert_err(decode(input), Error::Corrupt("mp3: no Layer III frame"));
    }
}

/// Frame starts of a 44.1 kHz MPEG-1 Layer III stream at 128 kbit/s.
fn cbr_frame_starts(data: &[u8]) -> Vec<usize> {
    (0..data.len().saturating_sub(2))
        .filter(|&p| data[p] == 0xFF && data[p + 1] == 0xFB && data[p + 2] & 0xFC == 0x90)
        .collect()
}

#[test]
fn junk_between_frames_and_trailing_tags_change_nothing() {
    let clean = fixture("mp3-cbr128-js-44k.mp3");
    let want = decode(&clean).unwrap();
    let starts = cbr_frame_starts(&clean);
    assert!(starts
        .windows(2)
        .all(|w| (417..=418).contains(&(w[1] - w[0]))));
    // Junk, with a false sync in it, between the second and third frame.
    let mut junk = clean[..starts[2]].to_vec();
    junk.extend_from_slice(&b"junk\xFF\xFBj\x00".repeat(40));
    junk.extend_from_slice(&clean[starts[2]..]);
    // An APEv2 tag (header, one item, footer), then an ID3v1 tag.
    let mut tagged = clean.clone();
    let item = [&5u32.to_le_bytes()[..], &[0; 4], b"Title\0Midas"].concat();
    for flags in [0xA000_0000u32, 0x8000_0000] {
        tagged.extend_from_slice(b"APETAGEX");
        tagged.extend_from_slice(&2000u32.to_le_bytes());
        tagged.extend_from_slice(&(item.len() as u32 + 32).to_le_bytes());
        tagged.extend_from_slice(&1u32.to_le_bytes());
        tagged.extend_from_slice(&flags.to_le_bytes());
        tagged.extend_from_slice(&[0; 8]);
        if flags & 0x2000_0000 != 0 {
            tagged.extend_from_slice(&item);
        }
    }
    tagged.extend_from_slice(b"TAG");
    tagged.extend_from_slice(&[b' '; 125]);
    for (what, input) in [("junk", junk), ("tags", tagged)] {
        assert_eq!(samples(&decode(&input).unwrap()), samples(&want), "{what}");
    }
}

#[test]
fn the_sample_limit_counts_the_trimmed_output() {
    let data = fixture("mp3-cbr128-js-44k.mp3");
    let total = reference("mp3-cbr128-js-44k.mp3").len() as u64;
    let limits = |max_audio_samples| Limits {
        max_audio_samples,
        ..Limits::default()
    };
    assert!(decode_with(&data, &limits(total)).is_ok());
    for max in [total - 1, 1000, 0] {
        assert_err(
            decode_with(&data, &limits(max)),
            Error::LimitExceeded("audio samples"),
        );
    }
}

/// Decodes `count` inputs made by `make` on every CPU; fails, naming the
/// input, if a decode panics. A hang would show as a test that never ends.
fn sweep(what: &str, count: usize, make: impl Fn(usize) -> Vec<u8> + Sync) {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|scope| {
        for first in 0..threads {
            let make = &make;
            scope.spawn(move || {
                for i in (first..count).step_by(threads) {
                    let input = make(i);
                    assert!(
                        catch_unwind(|| decode(&input)).is_ok(),
                        "{what} {i} panicked"
                    );
                }
            });
        }
    });
}

/// Every prefix of the smallest fixture; of the ID3-tagged one, every prefix
/// inside its tags and one in 7 across the frames, to keep the sweep
/// within seconds in debug builds.
#[test]
fn truncated_input_never_panics() {
    let small = fixture("mp3-mpeg25-8k.mp3");
    sweep("mpeg25-8k prefix", small.len() + 1, |i| small[..i].to_vec());
    let tagged = fixture("mp3-id3v2-44k.mp3");
    let lens: Vec<usize> = (0..=tagged.len())
        .filter(|&i| i < 128 || i + 160 > tagged.len() || i % 7 == 0)
        .collect();
    sweep("id3v2 prefix", lens.len(), |i| tagged[..lens[i]].to_vec());
}

/// 256 single-byte changes per fixture, spread evenly over the file, each
/// xor-ing a different non-zero pattern.
#[test]
fn flipped_bytes_never_panic() {
    for (name, ..) in FIXTURES {
        let data = fixture(name);
        sweep(name, 256, |i| {
            let mut bad = data.clone();
            bad[i * data.len() / 256] ^= (i % 255) as u8 + 1;
            bad
        });
    }
}
