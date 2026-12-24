//! The sound of WebM and Matroska files: the container's crate reaches every
//! codec through `DecodeContext::decode_nested`, never through a crate
//! dependency. The files are in `formats/matroska/tests/fixtures`, made by its
//! `fixtures.sh`.
#![cfg(all(
    feature = "mka",
    feature = "opus",
    feature = "vorbis",
    feature = "aac",
    feature = "mp3",
    feature = "flac",
    feature = "wav"
))]

use primateria::{AudioBuffer, Error, FormatId, Limits, Object, Samples};

/// The name of each file, its sample rate and its channels.
const FILES: [(&str, u32, u16); 11] = [
    ("mka-opus.webm", 48_000, 2),
    ("mka-live.webm", 48_000, 1),
    ("mka-video.webm", 48_000, 1),
    ("mka-vorbis.webm", 44_100, 2),
    ("mka-aac.mkv", 44_100, 2),
    ("mka-mp3.mkv", 44_100, 1),
    ("mka-flac.mka", 22_050, 1),
    ("mka-pcm-u8.mka", 8000, 2),
    ("mka-pcm-s16be.mka", 8000, 2),
    ("mka-pcm-s24le.mka", 8000, 1),
    ("mka-pcm-f32le.mka", 8000, 1),
];

fn fixture(name: &str) -> Vec<u8> {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../formats/matroska/tests/fixtures"
    );
    std::fs::read(format!("{folder}/{name}")).expect("read fixture")
}

fn decode(bytes: &[u8]) -> Result<AudioBuffer, Error> {
    match primateria::registry().decode(bytes, &Limits::default())? {
        Object::Audio(audio) => Ok(audio.buffer),
        other => panic!("not audio: {other:?}"),
    }
}

/// The samples on the scale of 16 bits.
fn scaled(samples: &Samples) -> Vec<f64> {
    match samples {
        Samples::U8(s) => s.iter().map(|&v| (f64::from(v) - 128.0) * 256.0).collect(),
        Samples::I16(s) => s.iter().map(|&v| v.into()).collect(),
        Samples::I24(s) => s.iter().map(|&v| f64::from(v) / 256.0).collect(),
        Samples::F32(s) => s.iter().map(|&v| f64::from(v) * 32768.0).collect(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn decodes_every_fixture_as_ffmpeg_does() {
    for (name, rate, channels) in FILES {
        let buffer = decode(&fixture(name)).expect(name);
        assert_eq!((buffer.sample_rate, buffer.channels), (rate, channels));
        let raw = fixture(&format!("{}.raw", name.split('.').next().unwrap()));
        let ours = scaled(&buffer.samples);
        assert_eq!(ours.len(), raw.len() / 2, "{name}");
        let theirs = raw
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]));
        let off = ours
            .iter()
            .zip(theirs)
            .map(|(a, b)| (a - f64::from(b)).abs());
        let off = off.fold(0.0, f64::max);
        assert!(off <= 1.0, "{name}: off by {off}");
    }
}

#[test]
fn converts_to_other_formats() {
    let registry = primateria::registry();
    let file = fixture("mka-live.webm");
    assert_eq!(registry.probe(&file), Some(FormatId::Mka));
    for id in registry.formats() {
        if id.class() == primateria::Class::Audio && registry.encoder(id).is_some() {
            let out = registry.convert(&file, id).expect("converts");
            assert_eq!(registry.probe(&out), Some(id));
        }
    }
}

#[test]
fn refuses_other_codecs_and_files_with_no_sound() {
    let error = decode(&fixture("unsupported-ac3.mka")).unwrap_err();
    let codec = Error::UnsupportedFeature("matroska: audio codec");
    assert_eq!(error.to_string(), codec.to_string());
    let error = decode(&fixture("silent.webm")).unwrap_err();
    let silent = Error::Corrupt("matroska: no sound track");
    assert_eq!(error.to_string(), silent.to_string());
}

/// An element with a size of 4 bytes.
fn element(id: &[u8], content: &[u8]) -> Vec<u8> {
    let size = (content.len() as u32 | 0x1000_0000).to_be_bytes();
    [id, &size, content].concat()
}

/// A file of 8-bit mono sound at 1 kHz, with `extra` in its track and `blocks`
/// after it. The track's number is 1.
fn pcm(extra: &[u8], blocks: &[u8]) -> Vec<u8> {
    let rate = element(b"\xB5", &1000f32.to_be_bytes());
    let audio = [rate, element(b"\x62\x64", &[8])].concat();
    let track = [
        element(b"\xD7", &[1]),
        element(b"\x83", &[2]),
        element(b"\x86", b"A_PCM/INT/LIT\0"),
        element(b"\xE1", &audio),
        extra.to_vec(),
    ]
    .concat();
    let tracks = element(b"\x16\x54\xAE\x6B", &element(b"\xAE", &track));
    let cluster = element(b"\x1F\x43\xB6\x75", blocks);
    let segment = element(b"\x18\x53\x80\x67", &[tracks, cluster].concat());
    [element(b"\x1A\x45\xDF\xA3", b""), segment].concat()
}

/// A block of track `track` with `flags`.
fn block(id: &[u8], track: u8, flags: u8, data: &[u8]) -> Vec<u8> {
    element(id, &[&[0x80 | track, 0, 0, flags], data].concat())
}

fn sound(file: &[u8]) -> Vec<u8> {
    match decode(file).expect("decodes").samples {
        Samples::U8(samples) => samples,
        other => panic!("{other:?}"),
    }
}

#[test]
fn blocks_of_every_kind() {
    // Another track's; three packets in one, of one size; and in a group, the
    // last 2 ms of which are not to be heard.
    let padding = element(b"\x75\xA2", &2_000_000i32.to_be_bytes());
    let group = [block(b"\xA1", 1, 0, b"ghijk"), padding].concat();
    let blocks = [
        block(b"\xA3", 2, 0, b"zzz"),
        block(b"\xA3", 1, 0x84, b"\x02abcdef"),
        element(b"\xA0", &group),
    ]
    .concat();
    assert_eq!(sound(&pcm(&[], &blocks)), b"abcdefghi");
}

#[test]
fn stripped_headers_are_put_back() {
    let encodings = |algorithm: u8, kind: u8, header: &[u8]| {
        let settings = element(b"\x42\x55", header);
        let compression = [element(b"\x42\x54", &[algorithm]), settings].concat();
        let kind = element(b"\x50\x33", &[kind]);
        let encoding = [kind, element(b"\x50\x34", &compression)].concat();
        element(b"\x6D\x80", &element(b"\x62\x40", &encoding))
    };
    let blocks = [block(b"\xA3", 1, 0, b"ab"), block(b"\xA3", 1, 0, b"cd")].concat();
    let file = pcm(&encodings(3, 0, b"--"), &blocks);
    assert_eq!(sound(&file), b"--ab--cd");
    // zlib, a header too long to be one, and encryption.
    for encodings in [
        encodings(0, 0, b""),
        encodings(3, 0, &[0; 17]),
        encodings(3, 1, b"--"),
    ] {
        let error = decode(&pcm(&encodings, &blocks)).unwrap_err();
        assert!(matches!(error, Error::UnsupportedFeature(_)), "{error}");
    }
}

#[test]
fn chained_files_are_refused() {
    let file = pcm(&[], &block(b"\xA3", 1, 0, b"ab"));
    let error = decode(&[&file[..], &file].concat()).unwrap_err();
    assert!(matches!(error, Error::UnsupportedFeature(_)), "{error}");
    // What else follows is not the file's.
    assert_eq!(sound(&[&file[..], b"\0\0\0"].concat()), b"ab");
}
