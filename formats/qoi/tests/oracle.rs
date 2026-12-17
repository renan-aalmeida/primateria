//! Tests against ffmpeg 6.0 as the oracle, through committed files: each
//! `qoi-<name>.qoi` was written by ffmpeg's QOI encoder and
//! `qoi-<name>.qoi.rgba` is ffmpeg's decode of it as raw RGBA. The commands are
//! in `src/fixture_gen.rs`; in short:
//!
//! ```text
//! ffmpeg -f lavfi -i testsrc2=size=64x48 -vf format=rgb24 -frames:v 1 -pix_fmt rgb24 qoi-rgb.qoi
//! ffmpeg -f lavfi -i testsrc2=size=63x47,format=rgba -vf colorchannelmixer=aa=0.5 \
//!     -frames:v 1 -pix_fmt rgba qoi-rgba.qoi
//! ffmpeg -f lavfi -i smptehdbars=size=128x72,format=rgba -vf geq=... -frames:v 1 \
//!     -pix_fmt rgba qoi-bars.qoi
//! ffmpeg -i qoi-<name>.qoi -f rawvideo -pix_fmt rgba qoi-<name>.qoi.rgba
//! ```

use primateria_core::{
    ColorSpace, Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Image,
    ImageBuffer, Limits, Object, PixelFormat, Probe, Result,
};
use primateria_format_qoi::{QoiDecoder, QoiEncoder, QoiProbe};

const FIXTURES: [&str; 3] = ["qoi-rgb.qoi", "qoi-rgba.qoi", "qoi-bars.qoi"];
const END_MARKER: [u8; 8] = [0, 0, 0, 0, 0, 0, 0, 1];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn decode_with(bytes: &[u8], limits: &Limits) -> Result<Image> {
    let object = QoiDecoder.decode(bytes, &DecodeContext::new(limits))?;
    Ok(object.as_image().expect("image object").clone())
}

fn decode(bytes: &[u8]) -> Result<Image> {
    decode_with(bytes, &Limits::default())
}

fn be32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// The fixture with its header's width and height replaced.
fn with_size(mut file: Vec<u8>, width: u32, height: u32) -> Vec<u8> {
    file[4..8].copy_from_slice(&width.to_be_bytes());
    file[8..12].copy_from_slice(&height.to_be_bytes());
    file
}

/// Each op of a well-formed file as (name, first pixel, pixel count), walked
/// independently of the decoder; asserts the end marker follows the last one.
fn ops(file: &[u8]) -> Vec<(&'static str, usize, usize)> {
    let pixels = be32(file, 4) as usize * be32(file, 8) as usize;
    let (mut at, mut done, mut out) = (14, 0, Vec::new());
    while done < pixels {
        let tag = file[at];
        let (name, len, count) = match (tag, tag >> 6) {
            (0xFE, _) => ("rgb", 4, 1),
            (0xFF, _) => ("rgba", 5, 1),
            (_, 0) => ("index", 1, 1),
            (_, 1) => ("diff", 1, 1),
            (_, 2) => ("luma", 2, 1),
            _ => ("run", 1, usize::from(tag & 0x3F) + 1),
        };
        out.push((name, done, count));
        at += len;
        done += count;
    }
    assert_eq!(done, pixels, "a run ends exactly at the last pixel");
    assert_eq!(&file[at..], END_MARKER, "end marker after the last op");
    out
}

#[test]
fn decodes_every_fixture_like_ffmpeg() {
    for name in FIXTURES {
        let file = fixture(name);
        let image = decode(&file).unwrap_or_else(|err| panic!("{name}: {err}"));
        let buffer = &image.buffer;
        assert_eq!(
            (buffer.width, buffer.height),
            (be32(&file, 4), be32(&file, 8)),
            "{name}"
        );
        let expected_format = if file[12] == 3 {
            PixelFormat::Rgb8
        } else {
            PixelFormat::Rgba8
        };
        assert_eq!(buffer.format, expected_format, "{name}");
        assert_eq!(image.color, ColorSpace::Srgb, "{name}");
        let ours = buffer.to_format(PixelFormat::Rgba8).unwrap();
        let oracle = fixture(&format!("{name}.rgba"));
        assert!(ours.data == oracle, "{name}: RGBA differs from ffmpeg");
    }
}

#[test]
fn fixtures_have_their_expected_shapes() {
    let shape = |name| {
        let file = fixture(name);
        (be32(&file, 4), be32(&file, 8), file[12], file[13])
    };
    assert_eq!(shape("qoi-rgb.qoi"), (64, 48, 3, 0));
    assert_eq!(shape("qoi-rgba.qoi"), (63, 47, 4, 0));
    assert_eq!(shape("qoi-bars.qoi"), (128, 72, 4, 0));
}

#[test]
fn bars_fixture_uses_every_op() {
    let ops = ops(&fixture("qoi-bars.qoi"));
    for name in ["rgb", "rgba", "index", "diff", "luma", "run"] {
        assert!(ops.iter().any(|op| op.0 == name), "no {name} op");
    }
    assert!(
        ops.windows(2)
            .any(|pair| pair[0].0 == "run" && pair[0].2 == 62 && pair[1].0 == "run"),
        "no run longer than 62 split in two"
    );
}

#[test]
fn encodes_every_fixture_byte_for_byte_like_ffmpeg() {
    for name in FIXTURES {
        let file = fixture(name);
        let object = Object::Image(decode(&file).unwrap());
        let ours = QoiEncoder
            .encode(&object, &EncodeOptions::default())
            .unwrap();
        let first_difference = ours.iter().zip(&file).position(|(a, b)| a != b);
        assert_eq!(first_difference, None, "{name}: first differing byte");
        assert_eq!(ours.len(), file.len(), "{name}: length");
    }
}

#[test]
fn encodes_the_ffmpeg_reference_pixels_like_ffmpeg() {
    // Independent of our decoder: encode ffmpeg's own decode.
    for name in FIXTURES {
        let file = fixture(name);
        let rgba = fixture(&format!("{name}.rgba"));
        let mut buffer = ImageBuffer::rgba8(be32(&file, 4), be32(&file, 8), rgba).unwrap();
        if file[12] == 3 {
            buffer = buffer.to_format(PixelFormat::Rgb8).unwrap().into_owned();
        }
        let ours = QoiEncoder
            .encode(
                &Object::Image(Image::new(buffer)),
                &EncodeOptions::default(),
            )
            .unwrap();
        assert!(ours == file, "{name}");
    }
}

#[test]
fn every_prefix_errors_until_the_last_op_and_never_panics() {
    for name in FIXTURES {
        let file = fixture(name);
        let full = decode(&file).unwrap();
        let ops_end = file.len() - END_MARKER.len();
        for len in 0..file.len() {
            match decode(&file[..len]) {
                Ok(image) => {
                    assert!(len >= ops_end, "{name}: prefix {len} decoded");
                    assert_eq!(image, full, "{name}: prefix {len}");
                }
                Err(err) => {
                    assert!(len < ops_end, "{name}: prefix {len}: {err}");
                    assert!(matches!(err, Error::Corrupt(_)), "{name}: prefix {len}");
                }
            }
        }
    }
}

#[test]
fn single_byte_flips_never_panic() {
    let file = fixture("qoi-rgba.qoi");
    let mut flipped = file.clone();
    for at in 0..file.len() {
        // 0x40 and 0x80 move a tag between op classes; 0xFF inverts it.
        for mask in [0x01, 0x40, 0x80, 0xFF] {
            flipped[at] = file[at] ^ mask;
            if let Ok(image) = decode(&flipped) {
                assert_eq!(image.buffer.width, be32(&flipped, 4));
                assert_eq!(image.buffer.height, be32(&flipped, 8));
            }
        }
        flipped[at] = file[at];
    }
}

#[test]
fn runs_that_overflow_the_pixel_count_are_corrupt() {
    // Shrink the image so that each of the first runs of the stream ends past
    // the new last pixel; the ops before it are untouched.
    let file = fixture("qoi-bars.qoi");
    let runs: Vec<_> = ops(&file)
        .into_iter()
        .filter(|op| op.0 == "run" && op.2 > 1)
        .take(50)
        .collect();
    assert_eq!(runs.len(), 50);
    for (_, start, count) in runs {
        let fits = with_size(file.clone(), (start + count) as u32, 1);
        assert!(decode(&fits).is_ok(), "run at {start} fits");
        let overflows = with_size(file.clone(), (start + count - 1) as u32, 1);
        assert!(
            matches!(
                decode(&overflows),
                Err(Error::Corrupt("qoi: run overflows image"))
            ),
            "run at {start}"
        );
    }
}

#[test]
fn huge_declared_dimensions_are_rejected_before_allocation() {
    let file = fixture("qoi-bars.qoi");
    assert!(matches!(
        decode(&with_size(file.clone(), u32::MAX, u32::MAX)),
        Err(Error::LimitExceeded("dimension"))
    ));
    assert!(matches!(
        decode(&with_size(file.clone(), 16_384, 16_384)),
        Err(Error::LimitExceeded("pixels"))
    ));
    // Limits that allow 16 Ti pixels: allocating them would abort the test.
    let open = Limits {
        max_input_bytes: usize::MAX,
        max_dimension: u32::MAX,
        max_pixels: u64::MAX,
        ..Limits::default()
    };
    assert!(matches!(
        decode_with(&with_size(file, 1 << 22, 1 << 22), &open),
        Err(Error::Corrupt("qoi: truncated data"))
    ));
}

#[test]
fn probe_answers_certain_weak_and_no() {
    for name in FIXTURES {
        assert_eq!(
            QoiProbe.probe(&fixture(name)),
            Confidence::Certain,
            "{name}"
        );
    }
    let mut bad_channels = fixture("qoi-rgb.qoi");
    bad_channels[12] = 2;
    assert_eq!(QoiProbe.probe(&bad_channels), Confidence::Weak);
    assert_eq!(
        QoiProbe.probe(&with_size(fixture("qoi-rgb.qoi"), 0, 48)),
        Confidence::Weak
    );
    for other in ["bmp-rgb24.bmp", "png-rgba8.png", "qoi-rgb.qoi.rgba"] {
        assert_eq!(QoiProbe.probe(&fixture(other)), Confidence::No, "{other}");
    }
}
