//! AAC in M4A and MP4 files: the container's crate reaches the AAC decoder
//! through `DecodeContext::decode_nested`, never through a crate dependency.
//! The files are in `formats/mp4/tests/fixtures`, made by its `fixtures.sh`.
#![cfg(all(feature = "m4a", feature = "aac"))]

use primateria::{AudioBuffer, Error, FormatId, Limits, Object, Samples};

fn fixture(name: &str) -> Vec<u8> {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../formats/mp4/tests/fixtures");
    std::fs::read(format!("{folder}/{name}")).expect("read fixture")
}

fn decode(bytes: &[u8]) -> Result<AudioBuffer, Error> {
    match primateria::registry().decode(bytes, &Limits::default())? {
        Object::Audio(audio) => Ok(audio.buffer),
        other => panic!("not audio: {other:?}"),
    }
}

#[test]
fn decodes_every_fixture_as_ffmpeg_does() {
    // 0.05 s; 0.2 s cut out of a longer file; and 0.4 s in fragments, whose
    // edit list, written before the end is known, leaves the filling there.
    for (name, rate, channels, frames) in [
        ("aac-mono.m4a", 44_100, 1, 2205),
        ("aac-cut.m4a", 44_100, 2, 8912),
        ("aac-fragmented.mp4", 48_000, 2, 20_480),
    ] {
        let buffer = decode(&fixture(name)).expect(name);
        let shape = (buffer.sample_rate, buffer.channels, buffer.frames());
        assert_eq!(shape, (rate, channels, frames), "{name}");
        let Samples::I16(ours) = buffer.samples else {
            panic!("{name}: not 16 bits");
        };
        // ffmpeg 6.0 does not cut the end where the edit list does.
        let raw = fixture(&format!("{}.raw", name.split('.').next().unwrap()));
        let raw = raw.as_chunks().0.iter().map(|b| i16::from_le_bytes(*b));
        assert!(
            (ours.len()..ours.len() + 2048).contains(&raw.len()),
            "{name}"
        );
        let off = ours.iter().zip(raw).map(|(&a, b)| a.abs_diff(b)).max();
        assert!(off <= Some(1), "{name}: off by {off:?}");
    }
}

#[test]
fn converts_to_other_formats() {
    let registry = primateria::registry();
    let file = fixture("aac-mono.m4a");
    for id in registry.formats() {
        if id.class() == primateria::Class::Audio && registry.encoder(id).is_some() {
            let out = registry.convert(&file, id).expect("converts");
            assert_eq!(registry.probe(&out), Some(id));
        }
    }
    let error = registry.convert(&file, FormatId::Aac).unwrap_err();
    assert!(matches!(error, Error::UnsupportedFormat), "{error}");
}

#[test]
fn settings_it_cannot_read_say_why() {
    let file = fixture("aac-mono.m4a");
    let esds = file.windows(4).position(|w| w == b"esds").unwrap();
    // The settings: a tag, a length in four bytes, then 5 bits of profile, 4
    // of sample rate and 4 of channels.
    let at = esds
        + file[esds..]
            .windows(5)
            .position(|w| w == b"\x05\x80\x80\x80\x05")
            .unwrap()
        + 5;
    assert_eq!(file[at..at + 2], [0x12, 0x08]);
    let error = |changes: &[(usize, u8)]| {
        let mut file = file.clone();
        for &(at, value) in changes {
            file[at] = value;
        }
        decode(&file).unwrap_err().to_string()
    };
    let cases = [
        (error(&[(at, 0x2A)]), "unsupported feature: aac: HE-AAC"),
        (
            error(&[(at, 0x0A)]),
            "unsupported feature: aac: profile other than LC",
        ),
        (
            error(&[(at, 0x17), (at + 1, 0x88)]),
            "unsupported feature: aac: unusual sample rate",
        ),
        (
            error(&[(at + 1, 0x0C)]),
            "unsupported feature: aac: 960-sample frames",
        ),
        (
            error(&[(at + 1, 0x00)]),
            "unsupported feature: aac: channels set by a frame",
        ),
        (
            error(&[(at + 1, 0x40)]),
            "unsupported feature: aac: more than 7.1 channels",
        ),
        (error(&[(at - 5, 0x06)]), "corrupt data: mp4: AAC settings"),
    ];
    for (i, (message, expected)) in cases.iter().enumerate() {
        assert_eq!(message, expected, "case {i}");
    }
}
