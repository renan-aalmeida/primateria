//! Tests against ffmpeg 6.0 as the oracle, through committed files: ffmpeg,
//! Windows' encoder and `synthetic.py` wrote the files in `tests/fixtures`,
//! and `<name>.raw` is ffmpeg's s16le decode of each. The commands are in
//! `fixtures.sh`.
//!
//! By hand on 2026-12-21, against ffmpeg too, with the same number of samples
//! every time. A minute of music from both encoders at 48 to 256 kbit/s, mono,
//! stereo and 5.1: no sample off by more than 1. 117 streams of
//! `synthetic.py`, three for each sample rate with 1, 2 and 6 channels, 40
//! frames each: the same, but for 9 samples beside peaks past 16 bits,
//! which are 32-bit rounding, and 242 in one stream past 2^31, whose sign
//! ffmpeg loses.

use std::panic::catch_unwind;

use primateria_core::{
    Audio, Confidence, DecodeContext, Decoder, Error, Limits, Probe, Result, Samples,
};
use primateria_format_aac::{AacDecoder, AacProbe};

/// Sample rate, channels and samples of each channel.
const FIXTURES: [(&str, u32, u16, usize); 18] = [
    ("aac-stereo-44k", 44_100, 2, 14_336),
    ("aac-intensity-48k", 48_000, 2, 16_384),
    ("aac-clicks-44k", 44_100, 1, 14_336),
    ("aac-6ch-48k", 48_000, 6, 7168),
    ("aac-windows-44k", 44_100, 2, 13_312),
    ("aac-synthetic-0", 96_000, 2, 4096),
    ("aac-synthetic-1", 88_200, 2, 4096),
    ("aac-synthetic-2", 64_000, 2, 4096),
    ("aac-synthetic-3", 48_000, 2, 4096),
    ("aac-synthetic-4", 44_100, 2, 4096),
    ("aac-synthetic-5", 32_000, 2, 4096),
    ("aac-synthetic-6", 24_000, 2, 4096),
    ("aac-synthetic-7", 22_050, 2, 4096),
    ("aac-synthetic-8", 16_000, 2, 4096),
    ("aac-synthetic-9", 12_000, 2, 4096),
    ("aac-synthetic-10", 11_025, 2, 4096),
    ("aac-synthetic-11", 8000, 2, 4096),
    ("aac-synthetic-12", 7350, 2, 4096),
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn decode_with(bytes: &[u8], limits: &Limits) -> Result<Audio> {
    let object = AacDecoder.decode(bytes, &DecodeContext::new(limits))?;
    Ok(object.as_audio().expect("audio object").clone())
}

fn decode(bytes: &[u8]) -> Result<Audio> {
    decode_with(bytes, &Limits::default())
}

fn samples(bytes: &[u8]) -> Vec<i16> {
    match decode(bytes).expect("decodes").buffer.samples {
        Samples::I16(samples) => samples,
        other => panic!("unexpected samples {other:?}"),
    }
}

fn error(bytes: &[u8]) -> String {
    decode(bytes).unwrap_err().to_string()
}

/// Where each frame of an ADTS file starts, and its end.
fn starts(file: &[u8]) -> Vec<usize> {
    let mut starts = vec![0];
    let mut at = 0;
    while at < file.len() {
        at += usize::from(file[at + 3] & 3) << 11
            | usize::from(file[at + 4]) << 3
            | usize::from(file[at + 5] >> 5);
        starts.push(at);
    }
    starts
}

/// An ADTS frame of 48 kHz AAC-LC whose payload is written as bits, with
/// spaces between fields.
fn frame(channels: u8, bits: &str) -> Vec<u8> {
    let mut bits: String = bits.split_whitespace().collect();
    while !bits.len().is_multiple_of(8) {
        bits.push('0');
    }
    let payload = (0..bits.len()).step_by(8);
    let payload = payload.map(|i| u8::from_str_radix(&bits[i..i + 8], 2).unwrap());
    let len = bits.len() / 8 + 7;
    let header = [
        0xFF,
        0xF1,
        0x4C | channels >> 2,
        channels << 6 | (len >> 11) as u8,
        (len >> 3) as u8,
        (len << 5) as u8 | 0x1F,
        0xFC,
    ];
    header.into_iter().chain(payload).collect()
}

/// A channel of no bands: gain, layout, no pulses, filters or gain control.
const EMPTY: &str = "01100100 0 00 0 000000 0 0 0 0";

#[test]
fn decodes_every_fixture_as_ffmpeg_does() {
    for (name, rate, channels, frames) in FIXTURES {
        let file = fixture(&format!("{name}.aac"));
        assert_eq!(AacProbe.probe(&file), Confidence::Certain, "{name}");
        let buffer = decode(&file).expect(name).buffer;
        let shape = (buffer.sample_rate, buffer.channels, buffer.frames());
        assert_eq!(shape, (rate, channels, frames), "{name}");
        let raw = fixture(&format!("{name}.raw"));
        let raw = raw.as_chunks().0.iter().map(|b| i16::from_le_bytes(*b));
        let ours = samples(&file);
        assert_eq!(ours.len(), raw.len(), "{name}");
        let off = ours.iter().zip(raw).map(|(&a, b)| a.abs_diff(b)).max();
        assert!(off <= Some(1), "{name}: off by {off:?}");
    }
}

#[test]
fn noise_under_a_mask_is_the_same_in_both_channels() {
    // Two bands of noise in each channel, the first with its level, the
    // second as loud.
    let channel = "10100000 1101 00010 100001010 0 0 0 0";
    let pair = |mask: &str| {
        let bits = format!("001 0000 1 0 00 0 000010 0 {mask} {channel} {channel} 111");
        let samples = samples(&frame(2, &bits).repeat(3));
        assert!(samples.iter().any(|&v| v.abs() > 10));
        let (pairs, _) = samples.as_chunks::<2>();
        pairs.iter().all(|[left, right]| left == right)
    };
    assert!(pair("10"));
    assert!(!pair("00"));
}

#[test]
fn a_broken_frame_is_silent_and_the_rest_unchanged() {
    // Without noise, which is drawn in sequence.
    let file = fixture("aac-windows-44k.aac");
    let clean = samples(&file);
    let starts = starts(&file);
    assert_eq!(starts.len() - 1, clean.len() / 2048);
    let mut broken = file.clone();
    broken[starts[5] + 7..starts[6]].fill(0xFF);
    let out = samples(&broken);
    assert_eq!(out.len(), clean.len());
    // The broken frame overlaps the next one.
    let (from, to) = (5 * 2048, 7 * 2048);
    assert!(out[..from] == clean[..from]);
    assert!(out[from..to] != clean[from..to]);
    assert!(out[to..] == clean[to..]);
}

#[test]
fn tags_and_junk_are_passed_over() {
    let file = fixture("aac-stereo-44k.aac");
    let clean = samples(&file);
    let starts = starts(&file);
    let tag = b"ID3\x04\0\0\0\0\x01\x02".iter().copied();
    let tagged: Vec<u8> = tag.chain([0xFF; 130]).chain(file.clone()).collect();
    assert_eq!(AacProbe.probe(&tagged), Confidence::Certain);
    assert!(samples(&tagged) == clean);
    let (before, after) = file.split_at(starts[3]);
    let junk = b"junk\xFF\xF1 and more".repeat(9);
    assert!(samples(&[before, &junk, after].concat()) == clean);
    // Cut within the last frame, which is then silent.
    let cut = samples(&file[..file.len() - 1]);
    assert_eq!(cut.len(), clean.len());
    assert!(cut[..clean.len() - 2048] == clean[..clean.len() - 2048]);
}

#[test]
fn a_lone_frame_is_a_weak_sign() {
    let one = frame(1, &format!("000 0000 {EMPTY} 111"));
    assert_eq!(AacProbe.probe(&one), Confidence::Weak);
    assert_eq!(samples(&one), [0; 1024]);
    assert_eq!(AacProbe.probe(&one.repeat(2)), Confidence::Certain);
    for other in [
        &b""[..],
        b"\xFF",
        b"ID3",
        b"\xFF\xFB\x90\x64\0\0\0\0",
        b"\xFF\xFEa\0b\0c\0",
    ] {
        assert_eq!(AacProbe.probe(other), Confidence::No, "{other:?}");
    }
}

#[test]
fn filling_is_passed_over() {
    // 15 says that a byte follows, which may be 0: 14 bytes.
    let zeros = "0".repeat(14 * 8);
    let one = frame(
        1,
        &format!("110 1111 00000000 {zeros} 000 0000 {EMPTY} 111"),
    );
    assert_eq!(samples(&one), [0; 1024]);
}

#[test]
fn unsupported_and_broken_files_say_why() {
    let mono = |bits: &str| error(&frame(1, bits));
    let header = |at: usize, value: u8| {
        let mut file = frame(1, &format!("000 0000 {EMPTY} 111")).repeat(2);
        let second = file.len() / 2;
        file[at] = value;
        file[second + at] = value;
        error(&file)
    };
    let mut change = frame(1, &format!("000 0000 {EMPTY} 111")).repeat(2);
    change.extend(frame(2, &format!("001 0000 0 {EMPTY} {EMPTY} 111")).repeat(2));
    let cases = [
        (error(b""), "corrupt data: aac: no frame"),
        (error(&[0; 99]), "corrupt data: aac: no frame"),
        (
            header(2, 0x0C),
            "unsupported feature: aac: profile other than LC",
        ),
        (
            header(3, 0x00),
            "unsupported feature: aac: channels set by a frame",
        ),
        (
            error(&frame(7, "111")),
            "unsupported feature: aac: 7.1 channels",
        ),
        (
            header(6, 0xFD),
            "unsupported feature: aac: several blocks in a frame",
        ),
        (
            error(&change),
            "unsupported feature: aac: sample rate or channels change",
        ),
        // Filling with an extension: bands made from others.
        (
            mono("110 0010 1101 000000000000"),
            "unsupported feature: aac: HE-AAC",
        ),
        (mono("010"), "unsupported feature: aac: coupled channel"),
        (
            mono("101"),
            "unsupported feature: aac: channels set by a frame",
        ),
        (mono("111"), "corrupt data: aac: missing channel"),
        (
            mono(&format!("000 0000 {EMPTY} 000 0000 {EMPTY} 111")),
            "corrupt data: aac: too many channels",
        ),
        (
            mono("000 0000 01100100 0 00 0 000000 0 0 0 1"),
            "unsupported feature: aac: gain control",
        ),
        (
            mono("000 0000 01100100 0 00 0 000000 1"),
            "corrupt data: aac: prediction in AAC-LC",
        ),
        (
            mono("000 0000 01100100 0 00 0 111111 0"),
            "corrupt data: aac: too many bands",
        ),
        (
            mono("000 0000 01100100 0 00 0 000001 0 1100"),
            "corrupt data: aac: reserved codebook",
        ),
        (
            mono("000 0000 01100100 0 00 0 000001 0 0001 00010"),
            "corrupt data: aac: section past the last band",
        ),
        (
            mono("000 0000 00000000 0 00 0 000001 0 0001 00001 100 00000000"),
            "corrupt data: aac: scale factor out of range",
        ),
        (
            mono("000 0000 01100100 0 10 0 0000 0000000 1 00000000000000"),
            "corrupt data: aac: pulses in short windows",
        ),
        (
            mono("000 0000 01100100 0 00 0 000000 0 1 00 111111 00000000"),
            "corrupt data: aac: pulse past the end",
        ),
        (
            mono("000 0000 01100100 0 00 0 000000 0 0 1 01 0 000001 11111 000"),
            "corrupt data: aac: TNS order",
        ),
        (
            mono(&format!("001 0000 1 0 00 0 000000 0 11 {EMPTY}")),
            "corrupt data: aac: stereo mask",
        ),
        (mono("000 0000 0110"), "corrupt data: aac: truncated frame"),
    ];
    for (i, (message, expected)) in cases.iter().enumerate() {
        assert_eq!(message, expected, "case {i}");
    }
}

#[test]
fn limits_apply_before_memory_does() {
    let file = fixture("aac-6ch-48k.aac");
    let with = |change: fn(&mut Limits)| {
        let mut limits = Limits::default();
        change(&mut limits);
        decode_with(&file, &limits)
    };
    assert!(with(|l| l.max_audio_samples = 7168 * 6).is_ok());
    let error = with(|l| l.max_audio_samples = 7168 * 6 - 1).unwrap_err();
    assert!(matches!(error, Error::LimitExceeded("audio samples")));
    let error = with(|l| l.max_input_bytes = 100).unwrap_err();
    assert!(matches!(error, Error::LimitExceeded("input bytes")));
}

#[test]
fn damaged_files_never_panic() {
    let names = ["aac-clicks-44k", "aac-windows-44k", "aac-synthetic-3"];
    std::thread::scope(|scope| {
        for name in names {
            scope.spawn(move || {
                let file = fixture(&format!("{name}.aac"));
                let check = |bytes: &[u8], at: usize| {
                    let done = catch_unwind(|| drop(decode(bytes)));
                    assert!(done.is_ok(), "{name} at {at}");
                };
                for i in 0..40 {
                    let len = i * file.len() / 40;
                    check(&file[..len], len);
                }
                for i in 0..120 {
                    let at = i * file.len() / 120;
                    let mut damaged = file.clone();
                    damaged[at] ^= i as u8 + 1;
                    check(&damaged, at);
                }
            });
        }
    });
}
