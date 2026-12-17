//! Tests against ffmpeg 6.0 as the oracle, through committed files: each
//! `wav-<name>.wav` was written by `ffmpeg -bitexact` and `wav-<name>.wav.raw`
//! is ffmpeg's decode of it as raw PCM (`-f u8`/`s16le`/`s24le`/`s32le`/
//! `f32le`). The commands are in `formats/wav/fixtures.sh`.

use primateria_core::{
    Audio, AudioBuffer, Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Limits,
    Object, Probe, Result, Samples,
};
use primateria_format_wav::{WavDecoder, WavEncoder, WavProbe};

/// (file, sample rate, channels, bits, float)
const FIXTURES: [(&str, u32, u16, u16, bool); 7] = [
    ("wav-u8-mono-8k.wav", 8_000, 1, 8, false),
    ("wav-s16-stereo-44k.wav", 44_100, 2, 16, false),
    ("wav-s24-stereo-48k.wav", 48_000, 2, 24, false),
    ("wav-s32-mono-16k.wav", 16_000, 1, 32, false),
    ("wav-f32-stereo-22k.wav", 22_050, 2, 32, true),
    ("wav-s16-6ch-8k.wav", 8_000, 6, 16, false),
    ("wav-s16-stereo-96k.wav", 96_000, 2, 16, false),
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn decode_with(bytes: &[u8], limits: &Limits) -> Result<AudioBuffer> {
    let object = WavDecoder.decode(bytes, &DecodeContext::new(limits))?;
    Ok(object.audio().expect("audio object").buffer.clone())
}

fn decode(bytes: &[u8]) -> Result<AudioBuffer> {
    decode_with(bytes, &Limits::default())
}

fn encode(buffer: AudioBuffer) -> Result<Vec<u8>> {
    WavEncoder.encode(
        &Object::Audio(Audio::new(buffer)),
        &EncodeOptions::default(),
    )
}

/// The samples as ffmpeg's raw little-endian PCM.
fn raw(samples: &Samples) -> Vec<u8> {
    match samples {
        Samples::U8(s) => s.clone(),
        Samples::I16(s) => s.iter().flat_map(|v| v.to_le_bytes()).collect(),
        Samples::I24(s) => s
            .iter()
            .flat_map(|v| v.to_le_bytes()[..3].to_vec())
            .collect(),
        Samples::I32(s) => s.iter().flat_map(|v| v.to_le_bytes()).collect(),
        Samples::F32(s) => s.iter().flat_map(|v| v.to_le_bytes()).collect(),
        _ => unreachable!("new Samples variant"),
    }
}

/// Byte offset of the size field of the first chunk named `id`.
fn size_at(file: &[u8], id: &[u8; 4]) -> usize {
    let mut at = 12;
    while &file[at..at + 4] != id {
        let size = u32::from_le_bytes(file[at + 4..at + 8].try_into().unwrap()) as usize;
        at += 8 + size + size % 2;
    }
    at + 4
}

fn set_u32(file: &mut [u8], at: usize, value: u32) {
    file[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn decodes_every_fixture_like_ffmpeg() {
    for (name, rate, channels, bits, float) in FIXTURES {
        let buffer = decode(&fixture(name)).unwrap_or_else(|err| panic!("{name}: {err}"));
        assert_eq!(
            (buffer.sample_rate, buffer.channels),
            (rate, channels),
            "{name}"
        );
        assert_eq!(buffer.samples.bits(), bits, "{name}");
        assert_eq!(matches!(buffer.samples, Samples::F32(_)), float, "{name}");
        let oracle = fixture(&format!("{name}.raw"));
        assert!(
            raw(&buffer.samples) == oracle,
            "{name}: PCM differs from ffmpeg"
        );
    }
}

#[test]
fn encodes_every_fixture_byte_for_byte_like_ffmpeg() {
    for (name, ..) in FIXTURES {
        let file = fixture(name);
        let ours = encode(decode(&file).unwrap()).unwrap();
        let first_difference = ours.iter().zip(&file).position(|(a, b)| a != b);
        assert_eq!(first_difference, None, "{name}: first differing byte");
        assert_eq!(ours.len(), file.len(), "{name}: length");
    }
}

#[test]
fn odd_sized_extra_chunks_are_skipped() {
    let file = fixture("wav-s16-stereo-44k.wav");
    let fmt_end = size_at(&file, b"fmt ") + 4 + 16;
    let mut odd = file[..12].to_vec();
    odd.extend_from_slice(b"JUNK\x03\0\0\0abc\0");
    odd.extend_from_slice(&file[12..fmt_end]);
    odd.extend_from_slice(b"odd \x01\0\0\0x\0");
    odd.extend_from_slice(&file[fmt_end..]);
    let riff_size = odd.len() as u32 - 8;
    set_u32(&mut odd, 4, riff_size);

    let buffer = decode(&odd).unwrap();
    assert!(raw(&buffer.samples) == fixture("wav-s16-stereo-44k.wav.raw"));
    assert!(
        encode(buffer).unwrap() == file,
        "re-encoding drops the chunks"
    );
}

#[test]
fn streamed_sizes_read_to_the_end_of_the_file() {
    // ffmpeg writing to a pipe leaves both sizes at 0xFFFFFFFF and writes no
    // pad byte; other streaming writers leave 0.
    for (name, ..) in FIXTURES {
        let mut file = fixture(name);
        let oracle = fixture(&format!("{name}.raw"));
        file.truncate(file.len() - oracle.len() % 2);
        let data_size = size_at(&file, b"data");
        for size in [u32::MAX, 0] {
            set_u32(&mut file, 4, size);
            set_u32(&mut file, data_size, size);
            let buffer = decode(&file).unwrap_or_else(|err| panic!("{name}: {err}"));
            assert!(raw(&buffer.samples) == oracle, "{name}: {size:#x}");
        }
    }
}

#[test]
fn every_prefix_errors_until_the_data_ends_and_never_panics() {
    for (name, ..) in FIXTURES {
        let file = fixture(name);
        let full = decode(&file).unwrap();
        let data_end = file.len() - fixture(&format!("{name}.raw")).len() % 2;
        for len in 0..file.len() {
            match decode(&file[..len]) {
                Ok(buffer) => {
                    assert!(len >= data_end, "{name}: prefix {len} decoded");
                    assert_eq!(buffer, full, "{name}: prefix {len}");
                }
                Err(err) => {
                    assert!(len < data_end, "{name}: prefix {len}: {err}");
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
fn header_byte_flips_never_panic() {
    // 256 flips per fixture, all in the first 128 bytes: the header, the
    // chunk sizes and the start of the data.
    for (name, ..) in FIXTURES {
        let file = fixture(name);
        let mut flipped = file.clone();
        for at in 0..128 {
            for mask in [0x01, 0xFF] {
                flipped[at] = file[at] ^ mask;
                if let Ok(buffer) = decode(&flipped) {
                    // Whatever decodes must also encode, or fail cleanly.
                    let _ = encode(buffer);
                }
            }
            flipped[at] = file[at];
        }
    }
}

#[test]
fn huge_data_size_is_rejected_without_allocating() {
    let mut file = fixture("wav-s24-stereo-48k.wav");
    let data_size = size_at(&file, b"data");
    set_u32(&mut file, data_size, 0xFFFF_FFF0);
    // Limits that would allow the 4 GB claim: only the file length stops it.
    let open = Limits {
        max_input_bytes: usize::MAX,
        max_audio_samples: u64::MAX,
        ..Limits::default()
    };
    assert!(matches!(
        decode_with(&file, &open),
        Err(Error::Corrupt("wav: data chunk overruns file"))
    ));
    // Read to the end of the file, it meets the sample limit before allocating.
    set_u32(&mut file, data_size, u32::MAX);
    let tight = Limits {
        max_audio_samples: 9_599,
        ..Limits::default()
    };
    assert!(matches!(
        decode_with(&file, &tight),
        Err(Error::LimitExceeded("audio samples"))
    ));
    assert_eq!(decode(&file).unwrap().samples.len(), 9_600);
}

#[test]
fn probe_is_certain_on_wav_and_no_on_other_files() {
    for (name, ..) in FIXTURES {
        assert_eq!(
            WavProbe.probe(&fixture(name)),
            Confidence::Certain,
            "{name}"
        );
    }
    for other in [
        "png-rgba8.png",
        "qoi-rgb.qoi",
        "bmp-rgb24.bmp",
        "gif89a-transparent.gif",
        "wav-s16-stereo-44k.wav.raw",
    ] {
        assert_eq!(WavProbe.probe(&fixture(other)), Confidence::No, "{other}");
    }
}
