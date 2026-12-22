//! Tests against ffmpeg 6.0 as the oracle, through committed files: ffmpeg
//! wrote each file in `tests/fixtures`, and `<name>.raw` is ffmpeg's decode
//! of it as little-endian PCM (s16le or s24le). The commands are in
//! `fixtures.sh`.
//!
//! Our encoder against other decoders, run by hand on 2026-12-21 with 77
//! files (a minute of music as 8, 16, 24 and 32 bits, mono, stereo and 5.1;
//! white noise; the 70 sounds in `C:\Windows\Media`): ffmpeg 6.0 decodes all
//! of them to the source's samples without a warning, and so does Windows
//! 10's own ALAC decoder with the six of them tried, but for 5.1, which it
//! gives in ALAC's channel order (as it does with ffmpeg's file).

use primateria_core::{
    Audio, AudioBuffer, Class, Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error,
    Limits, Object, Probe, Result, Samples, Value,
};
use primateria_format_mp4::{M4aDecoder, M4aEncoder, M4aProbe};

/// (file, sample rate, channels, bits).
const FIXTURES: [(&str, u32, u16, u16); 11] = [
    ("m4a-fragmented.m4a", 44_100, 2, 16),
    ("m4a-s16-stereo.m4a", 44_100, 2, 16),
    ("m4a-s24-stereo.m4a", 48_000, 2, 24),
    ("m4a-mono-order30.m4a", 8_000, 1, 16),
    ("m4a-level0.m4a", 22_050, 2, 16),
    ("m4a-noise.m4a", 44_100, 2, 16),
    ("m4a-6ch.m4a", 44_100, 6, 16),
    ("m4a-8ch.m4a", 44_100, 8, 16),
    ("m4a-edit.m4a", 44_100, 2, 16),
    ("mov-s16-stereo.mov", 44_100, 2, 16),
    ("mp4-video.mp4", 44_100, 2, 16),
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).expect("read fixture")
}

fn decode_with(bytes: &[u8], limits: &Limits) -> Result<Audio> {
    let object = M4aDecoder.decode(bytes, &DecodeContext::new(limits))?;
    Ok(object.as_audio().expect("audio object").clone())
}

fn decode(bytes: &[u8]) -> Result<Audio> {
    decode_with(bytes, &Limits::default())
}

fn encode(audio: Audio) -> Result<Vec<u8>> {
    M4aEncoder.encode(&Object::Audio(audio), &EncodeOptions::default())
}

fn audio(rate: u32, channels: u16, samples: Samples) -> Audio {
    Audio::new(AudioBuffer::new(rate, channels, samples).expect("valid buffer"))
}

/// `file` with what `change` makes of the box at `path`; the boxes around it
/// get their new sizes.
fn edit(file: &[u8], path: &[&[u8; 4]], change: &dyn Fn(&[u8]) -> Vec<u8>) -> Vec<u8> {
    let Some((kind, inner)) = path.split_first() else {
        return change(file);
    };
    let mut out = Vec::new();
    let mut at = 0;
    let mut found = false;
    while at < file.len() {
        let size = u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let body = &file[at + 8..at + size];
        if file[at + 4..at + 8] == **kind && !found {
            found = true;
            let body = edit(body, inner, change);
            out.extend((body.len() as u32 + 8).to_be_bytes());
            out.extend(*kind);
            out.extend(body);
        } else {
            out.extend(&file[at..at + size]);
        }
        at += size;
    }
    assert!(found, "no {} box", String::from_utf8_lossy(*kind));
    out
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

const TRACK: [&[u8; 4]; 2] = [b"moov", b"trak"];
const TABLES: [&[u8; 4]; 5] = [b"moov", b"trak", b"mdia", b"minf", b"stbl"];

/// Samples as ffmpeg's little-endian raw PCM of the same width.
fn raw(samples: &Samples) -> Vec<u8> {
    match samples {
        Samples::I16(s) => s.iter().flat_map(|v| v.to_le_bytes()).collect(),
        Samples::I24(s) => {
            let bytes = s.iter().flat_map(|v| v.to_le_bytes()[..3].to_vec());
            bytes.collect()
        }
        other => panic!("unexpected samples {other:?}"),
    }
}

#[test]
fn decodes_every_fixture_as_ffmpeg_does() {
    for (name, rate, channels, bits) in FIXTURES {
        let file = fixture(name);
        assert_eq!(M4aProbe.probe(&file), Confidence::Certain, "{name}");
        let buffer = decode(&file).expect(name).buffer;
        let shape = (buffer.sample_rate, buffer.channels, buffer.samples.bits());
        assert_eq!(shape, (rate, channels, bits), "{name}");
        let stem = name.split('.').next().unwrap_or(name);
        let expected = fixture(&format!("{stem}.raw"));
        assert!(raw(&buffer.samples) == expected, "{name}: samples differ");
    }
}

#[test]
fn what_we_encode_decodes_to_the_same_samples() {
    for (name, ..) in FIXTURES {
        let source = decode(&fixture(name)).expect(name);
        let file = encode(source.clone()).expect(name);
        assert_eq!(M4aProbe.probe(&file), Confidence::Certain, "{name}");
        assert!(decode(&file).expect(name) == source, "{name}");
        assert_eq!(encode(source).expect(name), file, "{name}: not the same");
    }
}

#[test]
fn every_length_depth_and_channel_count_round_trips() {
    // Around a packet, and around a chunk of 10 packets.
    for frames in [0, 1, 2, 9, 4095, 4096, 4097, 40_960, 40_961] {
        let samples = (0..frames).map(|i| (i % 91 * 300) as i16 - 9000).collect();
        let source = audio(192_000, 1, Samples::I16(samples));
        let back = decode(&encode(source.clone()).unwrap()).unwrap();
        assert!(back == source, "{frames} frames");
    }
    for channels in 1..=8 {
        let ends = |low: i32, high: i32| move |i: i32| [low, high, 0, i % 7][i as usize / 5 % 4];
        let values = 0..i32::from(channels) * 5000;
        let (min, max) = (-(1 << 23), (1 << 23) - 1);
        for samples in [
            Samples::I16(
                values
                    .clone()
                    .map(ends(-32_768, 32_767))
                    .map(|v| v as i16)
                    .collect(),
            ),
            Samples::I24(values.clone().map(ends(min, max)).collect()),
            Samples::I32(values.clone().map(ends(i32::MIN, i32::MAX)).collect()),
        ] {
            let source = audio(44_100, channels, samples);
            let back = decode(&encode(source.clone()).unwrap()).unwrap();
            assert!(back == source, "{channels} channels");
        }
    }
    let quiet = audio(8000, 1, Samples::U8(vec![0, 127, 128, 129, 255]));
    let back = decode(&encode(quiet).unwrap()).unwrap();
    assert_eq!(
        back.buffer.samples,
        Samples::I16(vec![-32_768, -256, 0, 256, 32_512])
    );
}

#[test]
fn what_an_m4a_cannot_hold_is_an_error() {
    let raw = |rate, channels, samples| {
        encode(Audio::new(AudioBuffer {
            sample_rate: rate,
            channels,
            samples,
        }))
    };
    let cases = [
        (
            raw(8000, 1, Samples::F32(vec![0.0])),
            "conversion would lose data: alac: float samples",
        ),
        (
            raw(8000, 9, Samples::I16(vec![0; 9])),
            "unsupported feature: alac: more than 8 channels",
        ),
        (
            raw(0, 1, Samples::U8(vec![])),
            "corrupt data: audio: zero sample rate",
        ),
        (
            raw(8000, 0, Samples::U8(vec![])),
            "corrupt data: audio: zero channels",
        ),
        (
            raw(8000, 2, Samples::I16(vec![0; 3])),
            "corrupt data: audio: samples not a multiple of channels",
        ),
        (
            raw(8000, 1, Samples::I24(vec![1 << 23])),
            "corrupt data: audio: 24-bit sample out of range",
        ),
    ];
    for (result, message) in cases {
        assert_eq!(result.unwrap_err().to_string(), message);
    }
    let data = M4aEncoder.encode(&Object::Data(Value::Null), &EncodeOptions::default());
    assert!(matches!(
        data,
        Err(Error::ClassMismatch {
            from: Class::Data,
            to: Class::Audio
        })
    ));
}

#[test]
fn an_edit_list_cuts_repeats_and_leaves_gaps_out() {
    let file = fixture("m4a-s16-stereo.m4a");
    let Samples::I16(all) = decode(&file).unwrap().buffer.samples else {
        panic!("16 bits");
    };
    let part = |from: usize, to: usize| all[from * 2..to * 2].to_vec();
    // Durations are in ms, starts in samples: 44.1 of them are 1 ms.
    let once = 1 << 16;
    let gap = u32::MAX;
    let cases = [
        (vec![100, 0, once], part(0, 4410)),
        (vec![100, 441, once], part(441, 4851)),
        (vec![50, gap, once, 100, 441, once], part(441, 4851)),
        (
            vec![10, 4410, once, 20, 0, once],
            [part(4410, 4851), part(0, 882)].concat(),
        ),
        // To the end: exactly, a rounding off, unknown, and past it.
        (vec![200, 0, once], all.clone()),
        (vec![100, 4410, once], part(4410, 8833)),
        (vec![0, 4410, once], part(4410, 8833)),
        (vec![9999, 8000, once], part(8000, 8833)),
        (vec![100, 9999, once], vec![]),
        (vec![100, gap, once], vec![]),
    ];
    for (list, expected) in cases {
        let count = list.len() as u32 / 3;
        for wide in [false, true] {
            let edited = edit(&file, &[&TRACK[..], &[b"edts", b"elst"]].concat(), &|_| {
                if !wide {
                    return [words(&[0, count]), words(&list)].concat();
                }
                let mut table = words(&[1 << 24, count]);
                for entry in list.chunks(3) {
                    table.extend(u64::from(entry[0]).to_be_bytes());
                    table.extend(i64::from(entry[1] as i32).to_be_bytes());
                    table.extend(entry[2].to_be_bytes());
                }
                table
            });
            let samples = decode(&edited).unwrap().buffer.samples;
            assert!(
                samples == Samples::I16(expected.clone()),
                "{list:?}, wide {wide}"
            );
        }
    }
    let slow = edit(&file, &[&TRACK[..], &[b"edts", b"elst"]].concat(), &|_| {
        words(&[0, 1, 100, 0, 1 << 15])
    });
    let err = decode(&slow).unwrap_err().to_string();
    assert_eq!(
        err,
        "unsupported feature: mp4: edit played at another speed"
    );
}

#[test]
fn long_offsets_long_boxes_and_uneven_chunks_read() {
    let file = fixture("m4a-s16-stereo.m4a");
    let expected = decode(&file).unwrap();
    // One chunk of 3 packets becomes chunks of 1 and 2, with 64-bit offsets.
    let first = edit(&file, &TABLES, &|tables| {
        let mut sizes = 0;
        let mut start = 0;
        edit(tables, &[b"stsz"], &|body| {
            assert_eq!(body[8..12], [0, 0, 0, 3]);
            body.to_vec()
        });
        let mut at = 0;
        while at < tables.len() {
            let size = u32::from_be_bytes(tables[at..at + 4].try_into().unwrap()) as usize;
            let word =
                |i: usize| u32::from_be_bytes(tables[at + 8 + i..at + 12 + i].try_into().unwrap());
            match &tables[at + 4..at + 8] {
                b"stsz" => sizes = word(12),
                b"stco" => start = word(8),
                _ => {}
            }
            at += size;
        }
        let tables = edit(tables, &[b"stsc"], &|_| words(&[0, 2, 1, 1, 1, 2, 2, 1]));
        let mut tables = edit(&tables, &[b"stco"], &|_| {
            words(&[0, 2, 0, start, 0, start + sizes])
        });
        let name = tables.windows(4).position(|w| w == b"stco").unwrap();
        tables[name..name + 4].copy_from_slice(b"co64");
        tables
    });
    assert!(decode(&first).unwrap() == expected, "co64");
    // The last box may say 0 for its size, or give it as 64 bits.
    let at = file.windows(4).position(|w| w == b"moov").unwrap() - 4;
    let open = [&file[..at], &[0; 4], &file[at + 4..]].concat();
    assert!(decode(&open).unwrap() == expected, "size 0");
    let size = (file.len() - at + 8) as u64;
    let long = [
        &file[..at],
        &[0, 0, 0, 1],
        b"moov",
        &size.to_be_bytes(),
        &file[at + 8..],
    ]
    .concat();
    assert!(decode(&long).unwrap() == expected, "64-bit size");
}

#[test]
fn unsupported_and_broken_files_say_why() {
    let error = |file: &[u8]| decode(file).unwrap_err().to_string();
    let file = fixture("m4a-s16-stereo.m4a");
    let table = |name: &'static [u8; 4], values: &[u32]| {
        error(&edit(&file, &[&TABLES[..], &[name]].concat(), &|_| {
            words(values)
        }))
    };
    let entry = |at: usize, value: u8| {
        error(&edit(&file, &[&TABLES[..], &[b"stsd"]].concat(), &|body| {
            let mut body = body.to_vec();
            body[at] = value;
            body
        }))
    };
    // The settings start after two box headers, 28 bytes of the entry and a
    // version and flags.
    let setting = 8 + 8 + 28 + 8 + 4;
    let cases = [
        (
            error(&fixture("aac-mono.m4a")),
            "unsupported feature: mp4: AAC audio",
        ),
        (
            error(&fixture("unsupported-silent.mp4")),
            "corrupt data: mp4: no sound track",
        ),
        (error(b""), "corrupt data: mp4: no moov box"),
        (
            error(&file[..file.len() - 1]),
            "corrupt data: mp4: truncated box",
        ),
        (
            table(b"stco", &[0, 1, u32::MAX]),
            "corrupt data: mp4: packet past the end",
        ),
        (
            table(b"stco", &[0, 0]),
            "corrupt data: mp4: packets in no chunk",
        ),
        (
            table(b"stco", &[0, 2, 0]),
            "corrupt data: mp4: truncated box",
        ),
        (
            table(b"stsc", &[0, 1, 1, 3, 2]),
            "unsupported feature: mp4: several sample descriptions",
        ),
        (
            table(b"stsz", &[0, 1, 3]),
            "corrupt data: alac: truncated packet",
        ),
        (entry(12, b'x'), "unsupported feature: mp4: audio codec"),
        (entry(setting + 1, 2), "limit exceeded: alac: packet length"),
        (entry(setting + 2, 0), "corrupt data: alac: packet length"),
        (
            entry(setting + 4, 1),
            "unsupported feature: alac: newer version",
        ),
        (
            entry(setting + 5, 12),
            "unsupported feature: alac: bit depth",
        ),
        (entry(setting + 8, 0), "corrupt data: alac: Rice limit is 0"),
        (
            entry(setting + 9, 1),
            "corrupt data: alac: too many channels",
        ),
        (entry(setting + 9, 3), "corrupt data: alac: missing channel"),
        (
            entry(setting + 9, 9),
            "unsupported feature: alac: more than 8 channels",
        ),
    ];
    for (i, (message, expected)) in cases.iter().enumerate() {
        assert_eq!(message, expected, "case {i}");
    }
    // The first packet, 100 times over.
    let mut stacked = file.clone();
    let offsets = [vec![0, 100], vec![44; 100]].concat();
    for (name, values) in [
        (b"stsz", vec![0, 11_100, 100]),
        (b"stsc", vec![0, 1, 1, 1, 1]),
        (b"stco", offsets),
    ] {
        stacked = edit(&stacked, &[&TABLES[..], &[name]].concat(), &|_| {
            words(&values)
        });
    }
    assert_eq!(error(&stacked), "corrupt data: mp4: packets overlap");
}

#[test]
fn fragments_that_leave_things_out() {
    let file = fixture("m4a-fragmented.m4a");
    let place = |kind: &[u8; 4]| file.windows(4).position(|w| w == kind).unwrap() + 4;
    // Flags are the box's bytes 1 to 3.
    let (track, run) = (place(b"tfhd"), place(b"trun"));
    let with = |changes: &[(usize, u8)]| {
        let mut file = file.clone();
        for &(at, value) in changes {
            file[at] = value;
        }
        decode(&file)
    };
    let whole = decode(&file).unwrap();
    assert_eq!(file[track + 1..track + 4], [0, 0, 0x39]);
    assert_eq!(file[run + 1..run + 4], [0, 0x03, 0x01]);
    // Another track's fragment.
    let other = with(&[(track + 7, 9)]).unwrap();
    assert!(other.buffer.frames() < whole.buffer.frames());
    // No size for each packet, and a default of zero.
    let sizes = [(run + 2, 1), (track + 22, 0), (track + 23, 0)];
    let error = with(&sizes).unwrap_err().to_string();
    assert_eq!(error, "corrupt data: mp4: packets without a size");
    let error = with(&[(run + 8, 0x7F)]).unwrap_err().to_string();
    assert_eq!(error, "corrupt data: mp4: packet past the end");
}

#[test]
fn limits_apply_before_memory_does() {
    let file = fixture("m4a-s16-stereo.m4a");
    let limits = Limits {
        max_audio_samples: 8833 * 2,
        ..Limits::default()
    };
    assert!(decode_with(&file, &limits).is_ok());
    let limits = Limits {
        max_audio_samples: 8833 * 2 - 1,
        ..Limits::default()
    };
    let err = decode_with(&file, &limits).unwrap_err();
    assert!(matches!(err, Error::LimitExceeded("audio samples")));
    let limits = Limits {
        max_input_bytes: file.len() - 1,
        ..Limits::default()
    };
    let err = decode_with(&file, &limits).unwrap_err();
    assert!(matches!(err, Error::LimitExceeded("input bytes")));
    // A list that plays the whole file 99 999 times.
    let repeated = edit(&file, &[&TRACK[..], &[b"edts", b"elst"]].concat(), &|_| {
        let mut table = words(&[0, 99_999]);
        (0..99_999).for_each(|_| table.extend(words(&[0, 0, 1 << 16])));
        table
    });
    let err = decode(&repeated).unwrap_err();
    assert!(matches!(err, Error::LimitExceeded("audio samples")));
}

#[test]
fn damaged_files_never_panic() {
    for name in ["m4a-mono-order30.m4a", "mov-s16-stereo.mov"] {
        let file = fixture(name);
        for len in (0..file.len()).step_by(101) {
            let _ = decode(&file[..len]);
        }
        // Every byte of the boxes, and one in many of the packets.
        let boxes = file.windows(4).position(|w| w == b"moov").unwrap();
        for at in (0..boxes).step_by(61).chain(boxes..file.len()) {
            let mut damaged = file.clone();
            damaged[at] ^= if at % 4 == 0 { 0xFF } else { 1 << (at % 8) };
            let _ = decode(&damaged);
        }
    }
}
