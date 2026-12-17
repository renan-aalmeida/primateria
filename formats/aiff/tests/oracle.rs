//! Tests against ffmpeg 6.0 as the oracle, through committed files: each
//! `aiff-<name>.aiff`/`.aifc` was written by ffmpeg's AIFF muxer with
//! `-bitexact`, and `aiff-<name>.raw` is ffmpeg's decode of it as
//! little-endian raw PCM (`u8` for the 8-bit file). The commands are in
//! `formats/aiff/fixtures.sh`.

use primateria_core::{
    Audio, AudioBuffer, Class, Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error,
    Image, ImageBuffer, Limits, Object, Probe, Result, Samples, Value,
};
use primateria_format_aiff::{AiffDecoder, AiffEncoder, AiffProbe};

#[derive(Clone, Copy)]
enum Raw {
    U8,
    S16,
    S24,
    S32,
    F32,
}

/// (file, raw sample format, sample rate, channels)
const FIXTURES: [(&str, Raw, u32, u16); 7] = [
    ("aiff-s16-stereo.aiff", Raw::S16, 44_100, 2),
    ("aiff-s24-mono.aiff", Raw::S24, 48_000, 1),
    ("aiff-s32-stereo.aiff", Raw::S32, 22_050, 2),
    ("aiff-s8-mono.aiff", Raw::U8, 8_000, 1),
    ("aiff-sowt.aifc", Raw::S16, 16_000, 2),
    ("aiff-fl32.aifc", Raw::F32, 48_000, 1),
    ("aiff-extra-chunks.aiff", Raw::S16, 22_050, 1),
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn raw_name(name: &str) -> String {
    format!("{}.raw", name.rsplit_once('.').unwrap().0)
}

/// ffmpeg's decode of `name`, independent of our decoder.
fn ffmpeg_samples(name: &str, raw: Raw) -> Samples {
    let bytes = fixture(&raw_name(name));
    match raw {
        Raw::U8 => Samples::U8(bytes),
        Raw::S16 => Samples::I16(
            bytes
                .chunks_exact(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]))
                .collect(),
        ),
        Raw::S24 => Samples::I24(
            bytes
                .chunks_exact(3)
                .map(|c| i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8)
                .collect(),
        ),
        Raw::S32 => Samples::I32(
            bytes
                .chunks_exact(4)
                .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect(),
        ),
        Raw::F32 => Samples::F32(
            bytes
                .chunks_exact(4)
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect(),
        ),
    }
}

/// Bit-exact equality: `F32` compares bit patterns, not float values.
fn same(a: &Samples, b: &Samples) -> bool {
    match (a, b) {
        (Samples::F32(a), Samples::F32(b)) => a
            .iter()
            .map(|v| v.to_bits())
            .eq(b.iter().map(|v| v.to_bits())),
        _ => a == b,
    }
}

fn decode_with(bytes: &[u8], limits: &Limits) -> Result<AudioBuffer> {
    let object = AiffDecoder.decode(bytes, &DecodeContext::new(limits))?;
    Ok(object.as_audio().expect("audio object").buffer.clone())
}

fn decode(bytes: &[u8]) -> Result<AudioBuffer> {
    decode_with(bytes, &Limits::default())
}

fn encode(buffer: &AudioBuffer) -> Vec<u8> {
    let object = Object::Audio(Audio::new(buffer.clone()));
    AiffEncoder
        .encode(&object, &EncodeOptions::default())
        .unwrap()
}

fn be32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// Where the SSND chunk of a well-formed file ends.
fn sound_end(file: &[u8]) -> usize {
    let at = file.windows(4).position(|w| w == b"SSND").unwrap();
    at + 8 + be32(file, at + 4) as usize
}

#[test]
fn decodes_every_fixture_like_ffmpeg() {
    for (name, raw, rate, channels) in FIXTURES {
        let buffer = decode(&fixture(name)).unwrap_or_else(|err| panic!("{name}: {err}"));
        assert_eq!(
            (buffer.sample_rate, buffer.channels),
            (rate, channels),
            "{name}"
        );
        let expected = ffmpeg_samples(name, raw);
        assert!(!expected.is_empty(), "{name}");
        assert!(
            same(&buffer.samples, &expected),
            "{name}: samples differ from ffmpeg"
        );
    }
}

#[test]
fn fixtures_have_their_expected_shapes() {
    // (form type, COMM bits, compression type)
    let shape = |name| {
        let file = fixture(name);
        let comm = file.windows(4).position(|w| w == b"COMM").unwrap() + 8;
        let compression = (&file[8..12] == b"AIFC").then(|| file[comm + 18..comm + 22].to_vec());
        (
            file[8..12].to_vec(),
            u16::from_be_bytes([file[comm + 6], file[comm + 7]]),
            compression,
        )
    };
    let aiff = |bits| (b"AIFF".to_vec(), bits, None);
    assert_eq!(shape("aiff-s16-stereo.aiff"), aiff(16));
    assert_eq!(shape("aiff-s24-mono.aiff"), aiff(24));
    assert_eq!(shape("aiff-s32-stereo.aiff"), aiff(32));
    assert_eq!(shape("aiff-s8-mono.aiff"), aiff(8));
    assert_eq!(shape("aiff-extra-chunks.aiff"), aiff(16));
    assert_eq!(
        shape("aiff-sowt.aifc"),
        (b"AIFC".to_vec(), 16, Some(b"sowt".to_vec()))
    );
    assert_eq!(
        shape("aiff-fl32.aifc"),
        (b"AIFC".to_vec(), 32, Some(b"fl32".to_vec()))
    );
    // An odd data length, so a pad byte ends the file.
    let s8 = fixture("aiff-s8-mono.aiff");
    assert_eq!((sound_end(&s8) % 2, s8.len() - sound_end(&s8)), (1, 1));
    // NAME and ANNO before COMM, an odd-sized ID3 chunk after SSND.
    let extra = fixture("aiff-extra-chunks.aiff");
    assert_eq!(&extra[12..16], b"NAME");
    assert_eq!(&extra[sound_end(&extra)..sound_end(&extra) + 4], b"ID3 ");
    assert_eq!(be32(&extra, sound_end(&extra) + 4) % 2, 1);
}

#[test]
fn encodes_like_ffmpeg_byte_for_byte() {
    // The fixtures in ffmpeg's own layout; sowt and the extra chunks are not
    // what either encoder writes from samples alone.
    for name in [
        "aiff-s16-stereo.aiff",
        "aiff-s24-mono.aiff",
        "aiff-s32-stereo.aiff",
        "aiff-s8-mono.aiff",
        "aiff-fl32.aifc",
    ] {
        let file = fixture(name);
        let ours = encode(&decode(&file).unwrap());
        let first_difference = ours.iter().zip(&file).position(|(a, b)| a != b);
        assert_eq!(first_difference, None, "{name}: first differing byte");
        assert_eq!(ours.len(), file.len(), "{name}: length");
    }
}

/// Our encoder's output of every fixture also went through
/// `ffmpeg -i ours.aif -f <raw> ours.raw` once during development (ffmpeg
/// 6.0, 2026-12-15): all 7 decoded to the same bytes as the fixture's `.raw`.
/// The sowt file comes back as plain big-endian AIFF and the extra-chunks
/// file without its NAME/ANNO/ID3 chunks; the other five are byte-identical
/// to ffmpeg's files (see `encodes_like_ffmpeg_byte_for_byte`).
#[test]
fn encoded_output_decodes_to_the_same_samples() {
    for (name, _, _, _) in FIXTURES {
        let buffer = decode(&fixture(name)).unwrap();
        let ours = encode(&buffer);
        assert_eq!(AiffProbe.probe(&ours), Confidence::Certain, "{name}");
        let back = decode(&ours).unwrap();
        assert_eq!(
            (back.sample_rate, back.channels),
            (buffer.sample_rate, buffer.channels)
        );
        assert!(same(&back.samples, &buffer.samples), "{name}");
        assert_eq!(encode(&back), ours, "{name}: deterministic");
    }
}

#[test]
fn uppercase_fl32_reads_like_lowercase() {
    let file = fixture("aiff-fl32.aifc");
    let at = file.windows(4).position(|w| w == b"fl32").unwrap();
    let mut upper = file.clone();
    upper[at..at + 4].copy_from_slice(b"FL32");
    assert!(same(
        &decode(&upper).unwrap().samples,
        &decode(&file).unwrap().samples
    ));
}

#[test]
fn every_prefix_errors_until_the_sound_data_ends_and_never_panics() {
    for (name, _, _, _) in FIXTURES {
        let file = fixture(name);
        let full = decode(&file).unwrap();
        let end = sound_end(&file);
        for len in 0..file.len() {
            match decode(&file[..len]) {
                Ok(buffer) => {
                    assert!(len >= end, "{name}: prefix {len} decoded");
                    assert!(same(&buffer.samples, &full.samples), "{name}: prefix {len}");
                }
                Err(err) => {
                    assert!(
                        matches!(err, Error::Corrupt(_)),
                        "{name}: prefix {len}: {err}"
                    );
                }
            }
        }
    }
}

#[test]
fn single_byte_flips_never_panic() {
    // 256 flips per fixture across the headers: 64 bytes, 4 masks each.
    for (name, _, _, _) in FIXTURES {
        let file = fixture(name);
        let mut flipped = file.clone();
        for at in 0..64 {
            for mask in [0x01, 0x10, 0x80, 0xFF] {
                flipped[at] = file[at] ^ mask;
                if let Ok(buffer) = decode(&flipped) {
                    assert_eq!(buffer.samples.len() % usize::from(buffer.channels), 0);
                }
            }
            flipped[at] = file[at];
        }
    }
}

#[test]
fn huge_frame_counts_are_rejected_before_allocation() {
    let mut file = fixture("aiff-s16-stereo.aiff");
    assert_eq!(&file[12..16], b"COMM");
    file[22..26].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(matches!(
        decode(&file),
        Err(Error::LimitExceeded("audio samples"))
    ));
    // Limits that allow 2^33 samples: allocating them would abort the test.
    let open = Limits {
        max_input_bytes: usize::MAX,
        max_audio_samples: u64::MAX,
        ..Limits::default()
    };
    assert!(matches!(
        decode_with(&file, &open),
        Err(Error::Corrupt("aiff: truncated sound data"))
    ));
}

#[test]
fn non_audio_objects_are_a_class_mismatch() {
    let image = Object::Image(Image::new(ImageBuffer::rgba8(1, 1, vec![0; 4]).unwrap()));
    for (object, from) in [
        (image, Class::Image),
        (Object::Data(Value::Null), Class::Data),
    ] {
        assert!(matches!(
            AiffEncoder.encode(&object, &EncodeOptions::default()),
            Err(Error::ClassMismatch { from: f, to: Class::Audio }) if f == from
        ));
    }
}

#[test]
fn probe_is_certain_on_aiff_and_no_on_other_fixtures() {
    for (name, _, _, _) in FIXTURES {
        assert_eq!(
            AiffProbe.probe(&fixture(name)),
            Confidence::Certain,
            "{name}"
        );
        let raw = raw_name(name);
        assert_eq!(AiffProbe.probe(&fixture(&raw)), Confidence::No, "{raw}");
    }
    for other in [
        "bmp-rgb24.bmp",
        "png-rgba8.png",
        "qoi-rgb.qoi",
        "gif87a-static.gif",
    ] {
        assert_eq!(AiffProbe.probe(&fixture(other)), Confidence::No, "{other}");
    }
}
