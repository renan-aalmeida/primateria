//! Differential tests against the `image` crate's TGA codec, plus the
//! fixtures where `image` 0.25 decodes differently and hostile input.
//!
//! Where `image` differs, by design:
//! - it ignores the 16-bit attribute bit, which we read as alpha when the
//!   descriptor's alpha bits are 1 (`tga-rgb16-attribute-alpha.tga`);
//! - it keeps 32-bit alpha when the alpha bits are 0, which we drop;
//! - it ignores the extension area's Attributes Type, which drops our alpha
//!   when it is 0-2 (`tga-footer-extension.tga`);
//! - it silently truncates RLE packets that overflow the image, which we
//!   reject as corrupt.
//!
//! Its 5-bit scaling table and its four origins match ours exactly.

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Image, ImageBuffer, Limits, Object,
    PixelFormat, Probe,
};
use primateria_format_tga::{TgaDecoder, TgaEncoder, TgaProbe};

fn fixtures_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures"))
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(fixtures_dir().join(name)).expect("read fixture")
}

fn ffmpeg_fixtures() -> Vec<String> {
    let mut names = Vec::new();
    for size in ["64x48", "63x47"] {
        for format in ["bgr24", "bgra", "gray", "pal8", "rgb555le"] {
            for rle in ["", "-rle"] {
                names.push(format!("tga-ffmpeg-{format}{rle}-{size}.tga"));
            }
        }
    }
    names
}

/// Hand-built fixtures that `image` decodes exactly as we do.
const HAND_BUILT_AGREED: [&str; 8] = [
    "tga-origin-bottom-left.tga",
    "tga-origin-bottom-right.tga",
    "tga-origin-top-left.tga",
    "tga-origin-top-right.tga",
    "tga-rle-cross-scanline.tga",
    "tga-cmap16.tga",
    "tga-gray-alpha16.tga",
    "tga-image-id.tga",
];

/// Hand-built fixtures where `image` differs on alpha.
const HAND_BUILT_DIFFERENT: [&str; 2] =
    ["tga-rgb16-attribute-alpha.tga", "tga-footer-extension.tga"];

fn all_fixtures() -> Vec<String> {
    let mut names = ffmpeg_fixtures();
    names.extend(HAND_BUILT_AGREED.iter().map(|name| name.to_string()));
    names.extend(HAND_BUILT_DIFFERENT.iter().map(|name| name.to_string()));
    names
}

fn decode(bytes: &[u8]) -> ImageBuffer {
    let object = TgaDecoder
        .decode(bytes, &DecodeContext::new(&Limits::default()))
        .expect("our decoder accepts the file");
    object.as_image().expect("image object").buffer.clone()
}

fn to_rgba(buffer: &ImageBuffer) -> Vec<u8> {
    buffer.to_format(PixelFormat::Rgba8).unwrap().data.clone()
}

fn oracle(bytes: &[u8]) -> image::RgbaImage {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Tga)
        .expect("oracle decodes the file")
        .to_rgba8()
}

fn assert_same_as_oracle(name: &str) -> ImageBuffer {
    let bytes = fixture(name);
    let ours = decode(&bytes);
    let theirs = oracle(&bytes);
    assert_eq!((ours.width, ours.height), theirs.dimensions(), "{name}");
    assert_eq!(to_rgba(&ours), theirs.as_raw().as_slice(), "{name}: RGBA");
    ours
}

#[test]
fn ffmpeg_fixtures_match_image_and_probe_certain() {
    for name in ffmpeg_fixtures() {
        let ours = assert_same_as_oracle(&name);
        let expected = if name.contains("bgra") {
            PixelFormat::Rgba8
        } else if name.contains("gray") {
            PixelFormat::Gray8
        } else {
            PixelFormat::Rgb8
        };
        assert_eq!(ours.format, expected, "{name}");
        let size = if name.ends_with("63x47.tga") {
            (63, 47)
        } else {
            (64, 48)
        };
        assert_eq!((ours.width, ours.height), size, "{name}");
        // ffmpeg writes the TGA 2.0 footer.
        assert_eq!(
            TgaProbe.probe(&fixture(&name)),
            Confidence::Certain,
            "{name}"
        );
    }
}

#[test]
fn ffmpeg_rle_fixtures_decode_like_the_raw_ones() {
    for name in ffmpeg_fixtures()
        .iter()
        .filter(|name| name.contains("-rle-"))
    {
        let raw = name.replace("-rle-", "-");
        assert_eq!(decode(&fixture(name)), decode(&fixture(&raw)), "{name}");
    }
}

#[test]
fn ffmpeg_bgra_fixture_keeps_half_alpha() {
    let ours = decode(&fixture("tga-ffmpeg-bgra-64x48.tga"));
    assert!(ours
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .all(|pixel| pixel[3] == 128));
}

#[test]
fn hand_built_fixtures_match_image_and_probe_weak() {
    for name in HAND_BUILT_AGREED {
        assert_same_as_oracle(name);
        assert_eq!(TgaProbe.probe(&fixture(name)), Confidence::Weak, "{name}");
    }
}

/// The picture `fixture_gen.rs` stores in every origin fixture.
fn origin_picture() -> Vec<u8> {
    let mut rgb = Vec::new();
    for y in 0..3u16 {
        for x in 0..5u16 {
            rgb.extend_from_slice(&[
                (x * 60) as u8,
                (y * 120) as u8,
                (250 - x * 40 - y * 15) as u8,
            ]);
        }
    }
    rgb
}

#[test]
fn all_four_origins_decode_to_the_same_picture() {
    for corner in ["bottom-left", "bottom-right", "top-left", "top-right"] {
        let ours = decode(&fixture(&format!("tga-origin-{corner}.tga")));
        assert_eq!(ours.format, PixelFormat::Rgb8);
        assert_eq!(ours.data, origin_picture(), "{corner}");
    }
}

#[test]
fn rle_packets_cross_scanlines() {
    // Run of 7 x A, raw B C D E, run of 4 x F, bottom-left: file rows from
    // the bottom are AAAAA, AABCD, EFFFF.
    let [a, b, c, d, e, f] = [
        [30, 20, 10],
        [60, 50, 40],
        [90, 80, 70],
        [120, 110, 100],
        [150, 140, 130],
        [180, 170, 160],
    ];
    let expected = [e, f, f, f, f, a, a, b, c, d, a, a, a, a, a].concat();
    assert_eq!(
        decode(&fixture("tga-rle-cross-scanline.tga")).data,
        expected
    );
}

#[test]
fn colour_map_with_16_bit_entries_starts_at_its_first_index() {
    // Indices 2 3 4 5 / 5 4 3 2 into red, green, blue, (10, 20, 30) scaled.
    let (red, green, blue, mixed) = ([255, 0, 0], [0, 255, 0], [0, 0, 255], [82, 165, 247]);
    let expected = [red, green, blue, mixed, mixed, blue, green, red].concat();
    let ours = decode(&fixture("tga-cmap16.tga"));
    assert_eq!(ours.format, PixelFormat::Rgb8);
    assert_eq!(ours.data, expected);
}

#[test]
fn grey_alpha_keeps_both_channels() {
    let ours = decode(&fixture("tga-gray-alpha16.tga"));
    assert_eq!(ours.format, PixelFormat::GrayAlpha8);
    // Bottom-left: file row 0 (pixels 0-3) is the last image row.
    let pixel = |i: u8| [i * 20, 255 - i * 20];
    let rows = [[8, 9, 10, 11], [4, 5, 6, 7], [0, 1, 2, 3]];
    let expected: Vec<u8> = rows.iter().flatten().flat_map(|&i| pixel(i)).collect();
    assert_eq!(ours.data, expected);
}

#[test]
fn attribute_bit_alpha_differs_from_image_only_in_alpha() {
    let bytes = fixture("tga-rgb16-attribute-alpha.tga");
    let ours = decode(&bytes);
    assert_eq!(ours.format, PixelFormat::Rgba8);
    let expected = [
        [255, 0, 0, 255],
        [0, 255, 0, 0],
        [0, 0, 255, 255],
        [255, 255, 255, 0],
        [8, 16, 25, 255],
        [123, 132, 140, 0],
        [247, 239, 230, 255],
        [0, 0, 0, 0],
    ]
    .concat();
    assert_eq!(ours.data, expected);
    let theirs = oracle(&bytes);
    let opaque: Vec<u8> = expected
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2], 255])
        .collect();
    assert_eq!(theirs.as_raw(), &opaque, "image ignores the attribute bit");
}

#[test]
fn extension_area_without_alpha_differs_from_image_only_in_alpha() {
    let bytes = fixture("tga-footer-extension.tga");
    assert_eq!(TgaProbe.probe(&bytes), Confidence::Certain);
    let ours = decode(&bytes);
    assert_eq!(ours.format, PixelFormat::Rgb8);
    // Stored BGRA bytes are 0, 10, 20, ...; alpha is dropped.
    let expected: Vec<u8> = (0..6u8)
        .flat_map(|i| [i * 40 + 20, i * 40 + 10, i * 40])
        .collect();
    assert_eq!(ours.data, expected);
    let theirs = oracle(&bytes);
    let with_alpha: Vec<u8> = (0..6u8)
        .flat_map(|i| [i * 40 + 20, i * 40 + 10, i * 40, i * 40 + 30])
        .collect();
    assert_eq!(theirs.as_raw(), &with_alpha, "image keeps the alpha");
}

#[test]
fn thirty_two_bit_alpha_without_alpha_bits_differs_from_image() {
    let mut bytes = fixture("tga-ffmpeg-bgra-63x47.tga");
    bytes[17] = 0x20; // alpha bits 8 -> 0
    let ours = decode(&bytes);
    assert_eq!(ours.format, PixelFormat::Rgb8);
    let theirs = oracle(&bytes);
    let opaque: Vec<u8> = theirs
        .as_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    assert_eq!(ours.data, opaque);
    assert!(theirs
        .as_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| p[3] == 128));
}

fn gradient(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let a = ((x * 7 + y * 3) % 256) as u8;
            data.extend_from_slice(&[(x * 5) as u8, (y * 6) as u8, ((x + y) * 3) as u8, a]);
        }
    }
    data
}

#[test]
fn image_decodes_our_output_to_the_source() {
    let (width, height) = (45u32, 37u32);
    let rgba = ImageBuffer::rgba8(width, height, gradient(width, height)).unwrap();
    for format in [
        PixelFormat::Rgba8,
        PixelFormat::Rgb8,
        PixelFormat::Gray8,
        PixelFormat::GrayAlpha8,
    ] {
        let source = rgba.to_format(format).unwrap().into_owned();
        let object = Object::Image(Image::new(source.clone()));
        let tga = TgaEncoder
            .encode(&object, &EncodeOptions::default())
            .expect("encode");
        let theirs = oracle(&tga);
        assert_eq!(theirs.dimensions(), (width, height), "{format:?}");
        assert_eq!(theirs.as_raw(), &to_rgba(&source), "{format:?}");
        assert_eq!(to_rgba(&decode(&tga)), to_rgba(&source), "{format:?}");
    }
}

#[test]
fn image_decodes_our_opaque_grey_alpha_as_colour() {
    let source = ImageBuffer::new(2, 1, PixelFormat::GrayAlpha8, vec![10, 255, 200, 255]).unwrap();
    let tga = TgaEncoder
        .encode(
            &Object::Image(Image::new(source)),
            &EncodeOptions::default(),
        )
        .unwrap();
    assert_eq!((tga[2], tga[16]), (2, 24));
    assert_eq!(
        oracle(&tga).as_raw(),
        &[10, 10, 10, 255, 200, 200, 200, 255]
    );
}

#[test]
fn every_prefix_of_every_fixture_is_handled_without_panic() {
    for name in all_fixtures() {
        let bytes = fixture(&name);
        for cut in 0..bytes.len() {
            let prefix = &bytes[..cut];
            let result = TgaDecoder.decode(prefix, &DecodeContext::new(&Limits::default()));
            if cut < 18 {
                assert!(result.is_err(), "{name}: {cut}-byte prefix decoded");
            }
            let _ = TgaProbe.probe(prefix);
        }
    }
}

#[test]
fn single_byte_flips_over_the_header_never_panic() {
    let limits = Limits {
        max_pixels: 1 << 20,
        ..Limits::default()
    };
    for name in all_fixtures() {
        let bytes = fixture(&name);
        for at in 0..18 {
            for mask in [1u8, 2, 4, 8, 16, 32, 64, 128, 255] {
                let mut flipped = bytes.clone();
                flipped[at] ^= mask;
                let _ = TgaDecoder.decode(&flipped, &DecodeContext::new(&limits));
                let _ = TgaProbe.probe(&flipped);
            }
        }
    }
}

#[test]
fn rle_overflow_in_a_fixture_is_corrupt() {
    // Lengthen the last packet of the grey RLE fixture by one pixel.
    let mut bytes = fixture("tga-ffmpeg-gray-rle-64x48.tga");
    let pixels: usize = 64 * 48;
    let mut at = 18;
    let mut seen = 0;
    loop {
        let count = usize::from(bytes[at] & 0x7F) + 1;
        let run = bytes[at] & 0x80 != 0;
        if seen + count == pixels {
            // The last packet: make it one pixel longer.
            assert!(count < 128, "last packet already full");
            bytes[at] += 1;
            if !run {
                bytes.insert(at + 1 + count, 0);
            }
            break;
        }
        seen += count;
        at += 1 + if run { 1 } else { count };
    }
    let error = TgaDecoder
        .decode(&bytes, &DecodeContext::new(&Limits::default()))
        .expect_err("overflow must fail");
    assert!(matches!(
        error,
        primateria_core::Error::Corrupt("tga: RLE packet overflows the image")
    ));
}

#[test]
fn huge_declared_dimensions_are_rejected_before_allocating() {
    for name in ["tga-ffmpeg-bgra-64x48.tga", "tga-ffmpeg-bgra-rle-64x48.tga"] {
        let mut bytes = fixture(name);
        bytes[12..16].copy_from_slice(&[0xFF; 4]); // 65535 x 65535
        let error = TgaDecoder
            .decode(&bytes, &DecodeContext::new(&Limits::default()))
            .expect_err("over the default limits");
        assert!(matches!(
            error,
            primateria_core::Error::LimitExceeded("dimension")
        ));
        // Without limits the input is far too short for 17 GB of pixels.
        let open = Limits {
            max_dimension: u32::MAX,
            max_pixels: u64::MAX,
            ..Limits::default()
        };
        let error = TgaDecoder
            .decode(&bytes, &DecodeContext::new(&open))
            .expect_err("too short");
        assert!(matches!(
            error,
            primateria_core::Error::Corrupt("tga: truncated pixel data")
        ));
    }
}

#[test]
fn other_formats_never_probe_certain_and_png_jpeg_bmp_probe_no() {
    let mut checked = 0;
    for entry in std::fs::read_dir(fixtures_dir()).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.starts_with("tga-") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let answer = TgaProbe.probe(&bytes);
        assert_ne!(answer, Confidence::Certain, "{name}");
        if [".png", ".jpg", ".bmp", ".gif", ".webp", ".tif"]
            .iter()
            .any(|extension| name.ends_with(extension))
        {
            assert_eq!(answer, Confidence::No, "{name}");
            checked += 1;
        }
    }
    assert!(checked > 50, "only {checked} fixtures checked");
}

#[test]
fn random_buffers_never_panic() {
    let limits = Limits {
        max_input_bytes: 4096,
        max_dimension: 64,
        max_pixels: 4096,
        ..Limits::default()
    };
    let mut state = 0x1234_5678u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state
    };
    for _ in 0..20_000 {
        let length = 18 + (next() % 200) as usize;
        let mut buffer: Vec<u8> = (0..length).map(|_| (next() >> 24) as u8).collect();
        // Mostly sane headers so the decoder gets past the header checks.
        buffer[1] = (next() % 2) as u8;
        buffer[2] = [1, 2, 3, 9, 10, 11][(next() % 6) as usize];
        buffer[7] = [15, 16, 24, 32][(next() % 4) as usize];
        buffer[12] = (next() % 9) as u8;
        buffer[13] = 0;
        buffer[14] = (next() % 9) as u8;
        buffer[15] = 0;
        buffer[16] = [8, 15, 16, 24, 32][(next() % 5) as usize];
        buffer[17] &= 0x3F;
        let _ = TgaDecoder.decode(&buffer, &DecodeContext::new(&limits));
        let _ = TgaProbe.probe(&buffer);
    }
}
