//! Tests against ffmpeg 6.0 as the oracle, through committed files: each
//! `flac-<name>.flac` was written by ffmpeg's FLAC encoder and
//! `flac-<name>.raw` is ffmpeg's decode of it as little-endian PCM (s16le,
//! s24le or s32le). The commands are in `formats/flac/fixtures.sh`.
//!
//! Our encoder against ffmpeg's decoder, run by hand on 2026-12-15 with
//! ffmpeg 6.0. `PRIMATERIA_FLAC_DUMP=<dir> cargo test -p primateria-format-flac --
//! --ignored dump` writes our encoding of every fixture, and the synthetic
//! streams of `src/encoder.rs` (depths 4 to 32 in steps of 4, wasted bits,
//! and a variable-block-size stream of every subframe type and escapes),
//! each next to the PCM ffmpeg should give for it, named by ffmpeg format:
//!
//! ```text
//! cd <dir>; for exp in *.u8 *.s16le *.s24le *.s32le; do
//!     ffmpeg -v error -i "${exp%.*}.flac" -f "${exp##*.}" - | cmp - "$exp"
//! done
//! ```
//!
//! Result: all 22 streams (12 fixtures, 10 synthetic) bit-exact, and
//! `ffmpeg -v warning` printed nothing for any of them. The outputs are not
//! committed: together they are about as large as the fixtures.

use primateria_core::{
    Audio, AudioBuffer, Class, Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error,
    Image, ImageBuffer, Limits, Object, Probe, Result, Samples, Value,
};
use primateria_format_flac::{FlacDecoder, FlacEncoder, FlacProbe};

/// (stem, sample rate, channels, bytes per sample in the `.raw`).
const FIXTURES: [(&str, u32, u16, usize); 12] = [
    ("flac-s16-stereo-44k-l5", 44_100, 2, 2),
    ("flac-s16-stereo-44k-l0", 44_100, 2, 2),
    ("flac-s24-stereo-48k-l8", 48_000, 2, 3),
    ("flac-mono-8k-l0", 8_000, 1, 2),
    ("flac-6ch-l5", 44_100, 6, 2),
    ("flac-noise-l8", 44_100, 2, 2),
    ("flac-lpc32-l8", 48_000, 1, 2),
    ("flac-s32-stereo-48k-l5", 48_000, 2, 4),
    ("flac-stereo-indep", 44_100, 2, 2),
    ("flac-stereo-left_side", 44_100, 2, 2),
    ("flac-stereo-right_side", 44_100, 2, 2),
    ("flac-stereo-mid_side", 44_100, 2, 2),
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn decode_with(bytes: &[u8], limits: &Limits) -> Result<Audio> {
    let object = FlacDecoder.decode(bytes, &DecodeContext::new(limits))?;
    Ok(object.as_audio().expect("audio object").clone())
}

fn decode(bytes: &[u8]) -> Result<Audio> {
    decode_with(bytes, &Limits::default())
}

fn encode(audio: Audio) -> Result<Vec<u8>> {
    FlacEncoder.encode(&Object::Audio(audio), &EncodeOptions::default())
}

/// Samples as ffmpeg's little-endian raw PCM of the same width.
fn raw(samples: &Samples) -> Vec<u8> {
    match samples {
        Samples::U8(s) => s.clone(),
        Samples::I16(s) => s.iter().flat_map(|v| v.to_le_bytes()).collect(),
        Samples::I24(s) => s
            .iter()
            .flat_map(|v| v.to_le_bytes()[..3].to_vec())
            .collect(),
        Samples::I32(s) => s.iter().flat_map(|v| v.to_le_bytes()).collect(),
        other => panic!("unexpected samples {other:?}"),
    }
}

#[test]
fn decodes_every_fixture_like_ffmpeg() {
    for (stem, rate, channels, width) in FIXTURES {
        let audio =
            decode(&fixture(&format!("{stem}.flac"))).unwrap_or_else(|e| panic!("{stem}: {e}"));
        let buffer = &audio.buffer;
        assert_eq!(
            (buffer.sample_rate, buffer.channels),
            (rate, channels),
            "{stem}"
        );
        assert_eq!(usize::from(buffer.samples.bits()) / 8, width, "{stem}");
        let oracle = fixture(&format!("{stem}.raw"));
        assert!(!oracle.is_empty(), "{stem}");
        assert!(
            raw(&buffer.samples) == oracle,
            "{stem}: PCM differs from ffmpeg"
        );
    }
}

#[test]
fn encoding_then_decoding_gives_the_same_samples() {
    for (stem, ..) in FIXTURES {
        let audio = decode(&fixture(&format!("{stem}.flac"))).unwrap();
        let ours = encode(audio.clone()).unwrap();
        assert_eq!(decode(&ours).unwrap(), audio, "{stem}");
        assert_eq!(encode(audio).unwrap(), ours, "{stem}: deterministic");
    }
}

/// Writes our encoding of every fixture to `$PRIMATERIA_FLAC_DUMP` for the ffmpeg
/// cross-check described at the top of this file.
#[test]
#[ignore]
fn dump_our_encodings_for_ffmpeg() {
    let dir = std::env::var("PRIMATERIA_FLAC_DUMP").expect("set PRIMATERIA_FLAC_DUMP");
    for (stem, _, _, width) in FIXTURES {
        let audio = decode(&fixture(&format!("{stem}.flac"))).unwrap();
        std::fs::write(format!("{dir}/{stem}.ours.flac"), encode(audio).unwrap()).unwrap();
        let format = ["s16le", "s24le", "s32le"][width - 2];
        std::fs::write(
            format!("{dir}/{stem}.ours.{format}"),
            fixture(&format!("{stem}.raw")),
        )
        .unwrap();
    }
}

#[test]
fn probe_is_certain_on_flac_and_no_on_anything_else() {
    for (stem, ..) in FIXTURES {
        let file = fixture(&format!("{stem}.flac"));
        assert_eq!(FlacProbe.probe(&file), Confidence::Certain, "{stem}");
        let raw = fixture(&format!("{stem}.raw"));
        assert_eq!(FlacProbe.probe(&raw), Confidence::No, "{stem}.raw");
    }
    // Ogg FLAC: the same stream inside Ogg pages.
    let mut ogg = b"OggS\0\x02".to_vec();
    ogg.extend_from_slice(&fixture("flac-mono-8k-l0.flac"));
    assert_eq!(FlacProbe.probe(&ogg), Confidence::No);
    for other in ["bmp-rgb24.bmp", "png-rgba8.png", "qoi-rgb.qoi"] {
        assert_eq!(FlacProbe.probe(&fixture(other)), Confidence::No, "{other}");
    }
}

/// The offset of the first frame: past `fLaC` and every metadata block.
fn frames_start(file: &[u8]) -> usize {
    let mut at = 4;
    loop {
        let last = file[at] & 0x80 != 0;
        at += 4 + u32::from_be_bytes([0, file[at + 1], file[at + 2], file[at + 3]]) as usize;
        if last {
            return at;
        }
    }
}

#[test]
fn truncations_error_or_decode_whole_frames_and_never_panic() {
    for (stem, ..) in FIXTURES {
        let file = fixture(&format!("{stem}.flac"));
        let full = raw(&decode(&file).unwrap().buffer.samples);
        // Only the stream without a STREAMINFO total may end at any frame.
        let known_total = total_of(&file) != 0;
        // Every prefix through the metadata and the first 512 frame bytes,
        // and in the last 16, with 64 evenly spaced between: each prefix
        // decodes all frames before the cut, so all of them would cost
        // O(len^2), minutes per fixture in a debug build.
        let head = (frames_start(&file) + 512).min(file.len());
        let tail = file.len().saturating_sub(16).max(head);
        let between = (0..64).map(|i| head + i * (tail - head) / 64);
        for len in (0..head).chain(between).chain(tail..file.len()) {
            match decode(&file[..len]) {
                Ok(audio) => {
                    assert!(!known_total, "{stem}: prefix {len} decoded");
                    assert!(
                        full.starts_with(&raw(&audio.buffer.samples)),
                        "{stem}: prefix {len}"
                    );
                }
                Err(err) => assert!(
                    matches!(err, Error::Corrupt(_)),
                    "{stem}: prefix {len}: {err}"
                ),
            }
        }
    }
}

#[test]
fn single_byte_flips_never_panic() {
    for (stem, ..) in FIXTURES {
        let file = fixture(&format!("{stem}.flac"));
        let mut flipped = file.clone();
        for i in 0..256 {
            // Spread over the file, header bytes included; the mask varies.
            let at = i * file.len() / 256;
            let mask = [0x01, 0x10, 0x80, 0xFF][i % 4];
            flipped[at] ^= mask;
            if let Ok(audio) = decode(&flipped) {
                let buffer = audio.buffer;
                assert_eq!(buffer.samples.len() % usize::from(buffer.channels), 0);
            }
            flipped[at] = file[at];
        }
    }
}

/// The total is the low 36 bits of STREAMINFO bytes 10..18 (file 18..26).
const TOTAL_MASK: u64 = (1 << 36) - 1;

fn total_of(file: &[u8]) -> u64 {
    u64::from_be_bytes(file[18..26].try_into().unwrap()) & TOTAL_MASK
}

/// The fixture with its STREAMINFO total samples replaced.
fn with_total(mut file: Vec<u8>, total: u64) -> Vec<u8> {
    let field = u64::from_be_bytes(file[18..26].try_into().unwrap()) & !TOTAL_MASK | total;
    file[18..26].copy_from_slice(&field.to_be_bytes());
    file
}

#[test]
fn a_huge_streaminfo_total_is_rejected_before_decoding() {
    let file = fixture("flac-s16-stereo-44k-l5.flac");
    assert_eq!(total_of(&file), 4851);
    assert_eq!(
        decode(&with_total(file.clone(), 100))
            .unwrap()
            .buffer
            .frames(),
        100
    );
    // 2^36 - 1 frames is the most the field holds.
    assert!(matches!(
        decode(&with_total(file.clone(), (1 << 36) - 1)),
        Err(Error::LimitExceeded("audio samples"))
    ));
    // Within the limit, a total the frames do not reach is truncation.
    assert!(matches!(
        decode(&with_total(file, 1 << 20)),
        Err(Error::Corrupt("flac: truncated data"))
    ));
}

#[test]
fn a_stream_without_a_total_grows_under_the_limit() {
    let file = fixture("flac-mono-8k-l0.flac");
    let at = |max_audio_samples| Limits {
        max_audio_samples,
        ..Limits::default()
    };
    assert_eq!(decode_with(&file, &at(2400)).unwrap().buffer.frames(), 2400);
    assert!(matches!(
        decode_with(&file, &at(2399)),
        Err(Error::LimitExceeded("audio samples"))
    ));
}

#[test]
fn float_samples_would_lose_data() {
    let buffer = AudioBuffer::new(48_000, 1, Samples::F32(vec![0.5; 16])).unwrap();
    assert!(matches!(
        encode(Audio::new(buffer)),
        Err(Error::WouldLoseData("flac: float samples"))
    ));
}

#[test]
fn non_audio_objects_are_a_class_mismatch() {
    let image = Object::Image(Image::new(ImageBuffer::rgba8(1, 1, vec![0; 4]).unwrap()));
    let data = Object::Data(Value::Null);
    for (object, from) in [(image, Class::Image), (data, Class::Data)] {
        let err = FlacEncoder
            .encode(&object, &EncodeOptions::default())
            .unwrap_err();
        assert!(
            matches!(err, Error::ClassMismatch { from: f, to: Class::Audio } if f == from),
            "{err}"
        );
    }
}
