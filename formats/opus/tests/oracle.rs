//! Tests against libopus 1.3.1, the reference decoder, as the oracle, through
//! committed files: libopus and `splice.py` wrote the files in
//! `tests/fixtures`, and `<name>.raw` is libopus' decode of each. The commands
//! are in `fixtures.sh`.
//!
//! By hand on 2026-12-21, 94 files of up to 8 seconds from libopus' encoder
//! (every frame size, 6 to 510 kbit/s, 8 to 48 kHz) and 583 more that were
//! spliced or damaged gave as many samples as libopus' decoder does. None was
//! off by more than 1, but for 31 samples in nine damaged files whose sound is
//! over 200 times too loud, where single precision ends. Where the kind of
//! frame changes without the piece that bridges it, which that encoder never
//! wrote, the first 5 ms differ: libopus makes up sound, and we fade.

use std::panic::catch_unwind;

use primateria_core::ogg::demux;
use primateria_core::{
    Audio, Confidence, DecodeContext, Decoder, Error, Limits, Probe, Result, Samples,
};
use primateria_format_opus::{OpusDecoder, OpusProbe};

/// Channels and samples of each channel.
const FIXTURES: [(&str, u16, usize); 23] = [
    ("opus-silk-8k", 1, 14_400),
    ("opus-silk-12k", 1, 14_400),
    ("opus-silk-16k", 1, 17_280),
    ("opus-silk-stereo", 2, 15_360),
    ("opus-hybrid", 1, 14_400),
    ("opus-hybrid-stereo", 2, 9600),
    ("opus-celt", 2, 9600),
    ("opus-celt-low", 2, 9600),
    ("opus-celt-clicks", 1, 14_400),
    ("opus-celt-2ms", 2, 7200),
    ("opus-celt-5ms", 1, 9600),
    ("opus-mode-hybrid-celt", 1, 26_400),
    ("opus-mode-celt-silk", 1, 4800),
    ("opus-splice-11", 2, 12_048),
    ("opus-splice-106", 2, 13_128),
    ("opus-splice-135", 2, 12_168),
    ("opus-splice-140", 1, 16_008),
    ("opus-splice-204", 1, 11_928),
    ("opus-splice-211", 2, 12_168),
    ("opus-splice-228", 1, 13_128),
    ("opus-splice-283", 2, 13_128),
    ("opus-splice-352", 1, 14_088),
    ("opus-splice-415", 2, 18_888),
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn decode_with(bytes: &[u8], limits: &Limits) -> Result<Audio> {
    let object = OpusDecoder.decode(bytes, &DecodeContext::new(limits))?;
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

/// Puts the checksum of an Ogg page right.
fn seal(page: &mut [u8]) {
    page[22..26].fill(0);
    let crc = page.iter().fold(0u32, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte) << 24, |crc, _| {
            crc << 1 ^ if crc >> 31 == 1 { 0x04C1_1DB7 } else { 0 }
        })
    });
    page[22..26].copy_from_slice(&crc.to_le_bytes());
}

fn page(flags: u8, granule: i64, packet: &[u8]) -> Vec<u8> {
    let mut page = [b"OggS\0", &[flags][..], &granule.to_le_bytes(), &[0; 12]].concat();
    page.push(packet.len() as u8 / 255 + 1);
    page.extend(vec![255; packet.len() / 255]);
    page.push((packet.len() % 255) as u8);
    page.extend(packet);
    seal(&mut page);
    page
}

/// An identification header of version 1 at 48 kHz.
fn head(channels: u8, skip: u16, gain: i16, family: u8) -> Vec<u8> {
    let mut head = [b"OpusHead\x01", &[channels][..], &skip.to_le_bytes()].concat();
    head.extend(48_000u32.to_le_bytes());
    head.extend(gain.to_le_bytes());
    head.push(family);
    head
}

/// A file of `packets` with 480 samples each, whose positions count from
/// `start` and end `cut` samples early.
fn file(head: &[u8], packets: &[Vec<u8>], start: i64, cut: i64, last: u8) -> Vec<u8> {
    let mut file = [page(2, 0, head), page(0, 0, b"OpusTags\0\0\0\0\0\0\0\0")].concat();
    for (i, packet) in packets.iter().enumerate() {
        let position = start + 480 * (i as i64 + 1);
        file.extend(if i + 1 == packets.len() {
            page(last, position - cut, packet)
        } else {
            page(0, position, packet)
        });
    }
    file
}

/// The audio packets of a fixture.
fn packets(name: &str) -> Vec<Vec<u8>> {
    let packets = demux(&fixture(name)).unwrap().packets;
    packets.into_iter().skip(2).map(|p| p.data).collect()
}

#[test]
fn decodes_every_fixture_as_libopus_does() {
    for (name, channels, frames) in FIXTURES {
        let file = fixture(&format!("{name}.opus"));
        assert_eq!(OpusProbe.probe(&file), Confidence::Certain, "{name}");
        let buffer = decode(&file).expect(name).buffer;
        let shape = (buffer.sample_rate, buffer.channels, buffer.frames());
        assert_eq!(shape, (48_000, channels, frames), "{name}");
        let raw = fixture(&format!("{name}.raw"));
        let raw = raw.as_chunks().0.iter().map(|b| i16::from_le_bytes(*b));
        let ours = samples(&file);
        assert_eq!(ours.len(), raw.len(), "{name}");
        let off = ours.iter().zip(raw).map(|(&a, b)| a.abs_diff(b)).max();
        // SILK is in integers, and the same to the bit.
        let silk = ["opus-silk-8k", "opus-silk-12k", "opus-silk-stereo"];
        let most = u16::from(!silk.contains(&name));
        assert!(off <= Some(most), "{name}: off by {off:?}");
    }
}

#[test]
fn headers_and_positions_say_which_samples_to_keep() {
    let packets = packets("opus-celt-low.opus");
    let total = packets.len() * 480;
    let all = samples(&file(&head(2, 0, 0, 0), &packets, 0, 0, 4));
    assert_eq!(all.len(), 2 * total);
    let kept = |skip: u16, start: i64, cut: i64, last: u8| {
        samples(&file(&head(2, skip, 0, 0), &packets, start, cut, last))
    };
    assert!(kept(312, 0, 0, 4) == all[624..]);
    // The end, even over several packets.
    assert!(kept(312, 0, 100, 4) == all[624..2 * (total - 100)]);
    assert!(kept(312, 0, 1500, 4) == all[624..2 * (total - 1500)]);
    // Cut out of a longer stream: positions do not start at 0.
    assert!(kept(312, 240_000, 100, 4) == all[624..2 * (total - 100)]);
    // Without a last page there is no end to trust.
    assert!(kept(0, 0, 100, 0) == all);
    assert_eq!(kept(312, 0, total as i64 - 300, 4), []);
    assert_eq!(kept(312, 0, 99_999, 4), []);
    // 6.02 dB down.
    let half = samples(&file(&head(2, 0, -1541, 0), &packets, 0, 0, 4));
    assert!(half
        .iter()
        .zip(&all)
        .all(|(&half, &all)| (2 * i32::from(half) - i32::from(all)).abs() <= 3));
}

#[test]
fn frames_left_out_are_silent_and_sound_comes_back() {
    let peak = |samples: &[i16]| samples.iter().map(|v| v.unsigned_abs()).max().unwrap();
    for name in ["opus-celt-low.opus", "opus-silk-12k.opus"] {
        let mut packets = packets(name);
        let channels = 1 + packets[0][0] / 4 % 2;
        let head = head(channels, 0, 0, 0);
        let whole = samples(&file(&head, &packets, 0, 0, 4));
        for packet in &mut packets[8..12] {
            // Only what says how long the frame is.
            packet.truncate(1);
        }
        let out = samples(&file(&head, &packets, 0, 0, 4));
        assert_eq!(out.len(), whole.len());
        let frame = |i: usize| i * 480 * usize::from(channels);
        assert!(out[..frame(8)] == whole[..frame(8)], "{name}");
        // The sound before fades out within a frame.
        assert_eq!(peak(&out[frame(9)..frame(12)]), 0, "{name}");
        let (after, before) = (peak(&out[frame(14)..]), peak(&whole[frame(14)..]));
        assert!(after > before / 2 && after < before * 2, "{name}");
    }
}

#[test]
fn unsupported_and_broken_files_say_why() {
    let packets = packets("opus-celt-low.opus");
    let with = |head: &[u8]| error(&file(head, &packets, 0, 0, 4));
    let good = head(2, 0, 0, 0);
    let mut version = good.clone();
    version[8] = 16;
    let tagless = [page(2, 0, &good), page(4, 480, &packets[0])].concat();
    let cases = [
        (error(b""), "corrupt data: opus: bad header"),
        (
            error(&[0; 99]),
            "corrupt data: ogg: missing capture pattern",
        ),
        (with(b"\x01vorbis"), "corrupt data: opus: bad header"),
        (with(&good[..18]), "corrupt data: opus: bad header"),
        (with(&version), "corrupt data: opus: bad header"),
        (with(&head(0, 0, 0, 0)), "corrupt data: opus: bad header"),
        (error(&tagless), "corrupt data: opus: bad header"),
        (
            with(&head(6, 0, 0, 1)),
            "unsupported feature: opus: more than 2 channels",
        ),
        (
            with(&head(2, 0, 0, 1)),
            "unsupported feature: opus: channel mapping",
        ),
        // Two frames of the same size in three bytes.
        (
            error(&file(&good, &[vec![0xF9, 1, 2, 3]], 0, 0, 4)),
            "corrupt data: opus: bad packet",
        ),
    ];
    for (i, (message, expected)) in cases.iter().enumerate() {
        assert_eq!(message, expected, "case {i}");
    }
    // Headers alone: no sound.
    assert_eq!(samples(&file(&good, &[], 0, 0, 4)), []);
}

#[test]
fn limits_apply_before_memory_does() {
    let file = fixture("opus-celt.opus");
    let with = |change: fn(&mut Limits)| {
        let mut limits = Limits::default();
        change(&mut limits);
        decode_with(&file, &limits)
    };
    assert!(with(|l| l.max_audio_samples = 9600 * 2).is_ok());
    let error = with(|l| l.max_audio_samples = 9600 * 2 - 1).unwrap_err();
    assert!(matches!(error, Error::LimitExceeded("audio samples")));
    let error = with(|l| l.max_input_bytes = 100).unwrap_err();
    assert!(matches!(error, Error::LimitExceeded("input bytes")));
}

#[test]
fn damaged_files_never_panic() {
    let names = [
        "opus-silk-stereo",
        "opus-hybrid-stereo",
        "opus-celt-clicks",
        "opus-celt-2ms",
    ];
    std::thread::scope(|scope| {
        for name in names {
            scope.spawn(move || {
                let whole = fixture(&format!("{name}.opus"));
                let check = |bytes: &[u8], at: usize| {
                    let done = catch_unwind(|| drop(decode(bytes)));
                    assert!(done.is_ok(), "{name} at {at}");
                };
                for i in 0..40 {
                    let len = i * whole.len() / 40;
                    check(&whole[..len], len);
                }
                // Within the packets, with the checksums put right.
                let packets = demux(&whole).unwrap().packets;
                let packets: Vec<_> = packets.into_iter().skip(2).map(|p| p.data).collect();
                let mut seed = 1u32;
                let mut random = |below: usize| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 8) as usize % below
                };
                for i in 0..60 {
                    let from = random(packets.len());
                    let mut some: Vec<_> = packets[from..].iter().take(4).cloned().collect();
                    for packet in &mut some {
                        let at = random(packet.len());
                        let len = 1 + random(packet.len() - at);
                        packet[at..at + len].fill_with(|| random(256) as u8);
                    }
                    check(&file(&head(2, 0, 0, 0), &some, 0, 0, 4), i);
                }
            });
        }
    });
}
