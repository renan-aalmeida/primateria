//! EXIF orientation end to end. The orientation is written into committed
//! fixtures by hand (there is no exiftool). `Registry::decode` must report it
//! and keep the stored pixels; `Registry::convert` must turn the pixels upright
//! the way `image` does (`ImageDecoder::orientation` and
//! `DynamicImage::apply_orientation`).

#![cfg(all(feature = "png", feature = "jpeg", feature = "webp", feature = "tiff"))]

use std::io::Cursor;

use image::{metadata::Orientation, DynamicImage, ImageDecoder, ImageReader, RgbaImage};
use primateria::{apply_orientation, registry, FormatId, Image, Limits};

/// JPEG and WebP 64x48, PNG 13x11, TIFF 8x6 little- and big-endian.
const FIXTURES: [&str; 5] = [
    "jpeg-progressive-444.jpg",
    "png-rgba8.png",
    "lossless.webp",
    "tiff-rgb8-none.tif",
    "tiff-rgb8-big-endian.tif",
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn decode(bytes: &[u8]) -> Image {
    let object = registry()
        .decode(bytes, &Limits::default())
        .expect("decode");
    object.as_image().expect("image").clone()
}

/// TIFF-structured EXIF: IFD0 at 8 with one entry, Orientation (SHORT, count 1).
fn exif_blob(value: u16, big_endian: bool) -> Vec<u8> {
    let u16b = |v: u16| {
        if big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let u32b = |v: u32| {
        if big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let order: &[u8] = if big_endian { b"MM\0*" } else { b"II*\0" };
    [
        order,
        &u32b(8),
        &u16b(1),
        &u16b(0x0112),
        &u16b(3),
        &u32b(1),
        &u16b(value),
        &[0, 0],
        &u32b(0),
    ]
    .concat()
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |c, _| {
            if c & 1 == 1 {
                (c >> 1) ^ 0xEDB8_8320
            } else {
                c >> 1
            }
        })
    })
}

/// `exif` inserted into a JPEG (APP1 right after SOI), a PNG (`eXIf` with its
/// CRC before the first IDAT) or a simple WebP (rewrapped as VP8X with the EXIF
/// flag, its image chunk, then `EXIF`, with the RIFF size fixed).
fn with_exif(name: &str, exif: &[u8]) -> Vec<u8> {
    let file = fixture(name);
    if name.ends_with(".jpg") {
        let len = u16::try_from(8 + exif.len()).unwrap().to_be_bytes();
        return [
            &file[..2],
            &[0xFF, 0xE1],
            &len,
            b"Exif\0\0",
            exif,
            &file[2..],
        ]
        .concat();
    }
    if name.ends_with(".png") {
        let mut at = 8;
        while &file[at + 4..at + 8] != b"IDAT" {
            at += 12 + u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        }
        let body = [b"eXIf", exif].concat();
        let len = u32::try_from(exif.len()).unwrap().to_be_bytes();
        return [
            &file[..at],
            &len,
            &body,
            &crc32(&body).to_be_bytes(),
            &file[at..],
        ]
        .concat();
    }
    assert!(name.ends_with(".webp") && &file[12..16] != b"VP8X");
    let chunk = |fourcc: &[u8], data: &[u8]| {
        let len = u32::try_from(data.len()).unwrap().to_le_bytes();
        [fourcc, &len, data, &vec![0; data.len() % 2]].concat()
    };
    let canvas = decode(&file).buffer;
    let mut vp8x = vec![0x08 | 0x10, 0, 0, 0]; // EXIF and alpha flags
    vp8x.extend_from_slice(&(canvas.width - 1).to_le_bytes()[..3]);
    vp8x.extend_from_slice(&(canvas.height - 1).to_le_bytes()[..3]);
    let riff_end = 8 + u32::from_le_bytes(file[4..8].try_into().unwrap()) as usize;
    let body = [
        &b"WEBP"[..],
        &chunk(b"VP8X", &vp8x),
        &file[12..riff_end],
        &chunk(b"EXIF", exif),
    ]
    .concat();
    let size = u32::try_from(body.len()).unwrap().to_le_bytes();
    [&b"RIFF"[..], &size, &body].concat()
}

/// The TIFF fixture with IFD0 copied to the end of the file plus an
/// Orientation entry, and the header pointing at the copy. Out-of-line values
/// keep their offsets.
fn tiff_with_orientation(name: &str, value: u16) -> Vec<u8> {
    let tiff = fixture(name);
    let big_endian = tiff.starts_with(b"MM");
    let u16b = |v: u16| {
        if big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let u32b = |v: u32| {
        if big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let read_u16 = |b: &[u8]| {
        let raw = [b[0], b[1]];
        if big_endian {
            u16::from_be_bytes(raw)
        } else {
            u16::from_le_bytes(raw)
        }
    };
    let raw = tiff[4..8].try_into().unwrap();
    let ifd = if big_endian {
        u32::from_be_bytes(raw)
    } else {
        u32::from_le_bytes(raw)
    } as usize;
    let count = usize::from(read_u16(&tiff[ifd..]));
    let mut entries: Vec<Vec<u8>> = (0..count)
        .map(|i| tiff[ifd + 2 + 12 * i..][..12].to_vec())
        .filter(|entry| read_u16(entry) != 274)
        .collect();
    entries.push([u16b(274), u16b(3)].concat());
    entries
        .last_mut()
        .unwrap()
        .extend([u32b(1).as_slice(), &u16b(value), &[0, 0]].concat());
    entries.sort_by_key(|entry| read_u16(entry));

    let mut out = tiff.clone();
    out.resize(out.len() + out.len() % 2, 0); // IFDs start on a word boundary
    let at = u32::try_from(out.len()).unwrap();
    out[4..8].copy_from_slice(&u32b(at));
    out.extend(u16b(u16::try_from(entries.len()).unwrap()));
    out.extend(entries.concat());
    out.extend(u32b(0));
    out
}

fn with_orientation(name: &str, value: u8) -> Vec<u8> {
    if name.ends_with(".tif") {
        tiff_with_orientation(name, value.into())
    } else {
        with_exif(name, &exif_blob(value.into(), value.is_multiple_of(2)))
    }
}

/// `image`'s decode, orientation and `apply_orientation`.
fn oracle(file: &[u8], value: u8) -> RgbaImage {
    let orientation = Orientation::from_exif(value).unwrap();
    let mut decoder = ImageReader::new(Cursor::new(file))
        .with_guessed_format()
        .unwrap()
        .into_decoder()
        .expect("oracle decoder");
    assert_eq!(
        decoder.orientation().unwrap(),
        orientation,
        "oracle orientation"
    );
    let mut image = DynamicImage::from_decoder(decoder).expect("oracle decode");
    image.apply_orientation(orientation);
    image.to_rgba8()
}

#[test]
fn decode_reports_the_orientation_and_keeps_the_stored_pixels() {
    for name in FIXTURES {
        let stored = decode(&fixture(name)).buffer;
        for value in 1..=8 {
            let image = decode(&with_orientation(name, value));
            assert_eq!(image.meta.orientation, Some(value), "{name} {value}");
            assert_eq!(image.buffer, stored, "{name} {value}");
            let exif =
                (!name.ends_with(".tif")).then(|| exif_blob(value.into(), value.is_multiple_of(2)));
            assert_eq!(image.meta.exif, exif, "{name} {value}");
        }
    }
}

#[test]
fn convert_turns_the_pixels_upright_like_image() {
    for name in FIXTURES {
        // Our JPEG decoder is within 2 of zune-jpeg on this fixture (see the jpeg oracle tests).
        let allowed = if name.ends_with(".jpg") { 2 } else { 0 };
        for value in 1..=8 {
            let file = with_orientation(name, value);
            let png = registry().convert(&file, FormatId::Png).expect("convert");
            let ours = decode(&png).buffer;
            let upright = apply_orientation(decode(&file)).unwrap();
            assert_eq!(
                ours, upright.buffer,
                "{name} {value}: convert applies the transform"
            );

            let expected = oracle(&file, value);
            assert_eq!(
                (ours.width, ours.height),
                expected.dimensions(),
                "{name} {value}"
            );
            let max_diff = ours
                .data
                .iter()
                .zip(expected.as_raw())
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap();
            assert!(
                max_diff <= allowed,
                "{name} {value}: max diff {max_diff} against image"
            );
        }
    }
}

#[test]
fn malformed_exif_still_decodes_without_an_orientation() {
    let valid = exif_blob(6, false);
    let nine = exif_blob(9, true);
    let malformed: [&[u8]; 4] = [b"", b"not exif", &valid[..12], &nine];
    for name in ["jpeg-progressive-444.jpg", "png-rgba8.png", "lossless.webp"] {
        let stored = decode(&fixture(name)).buffer;
        for blob in malformed {
            let file = with_exif(name, blob);
            let image = decode(&file);
            assert_eq!(image.meta.orientation, None, "{name} {blob:?}");
            assert_eq!(image.meta.exif.as_deref(), Some(blob), "{name} {blob:?}");
            assert_eq!(image.buffer, stored, "{name} {blob:?}");
            let png = registry().convert(&file, FormatId::Png).expect("convert");
            assert_eq!(decode(&png).buffer, stored, "{name} {blob:?}");
        }
    }
    for name in ["tiff-rgb8-none.tif", "tiff-rgb8-big-endian.tif"] {
        let stored = decode(&fixture(name)).buffer;
        for value in [0, 9] {
            let file = tiff_with_orientation(name, value);
            assert_eq!(decode(&file).meta.orientation, Some(1), "{name} {value}");
            let png = registry().convert(&file, FormatId::Png).expect("convert");
            assert_eq!(decode(&png).buffer, stored, "{name} {value}");
        }
    }
}
