//! Encoder: one deterministic shape, baseline little-endian uncompressed TIFF.

use midas_core::{EncodeOptions, Encoder, Error, ImageBuffer, Object, PixelFormat, Result};

pub(crate) const PIXELS_OFFSET_RGB8: u32 = 140;
pub(crate) const PIXELS_OFFSET_RGBA8: u32 = 154;
pub(crate) const BITS_OFFSET_RGB8: u32 = 134;
pub(crate) const BITS_OFFSET_RGBA8: u32 = 146;

const TAG_IMAGE_WIDTH: u16 = 256;
const TAG_IMAGE_LENGTH: u16 = 257;
const TAG_BITS_PER_SAMPLE: u16 = 258;
const TAG_COMPRESSION: u16 = 259;
const TAG_PHOTOMETRIC: u16 = 262;
const TAG_STRIP_OFFSETS: u16 = 273;
const TAG_SAMPLES_PER_PIXEL: u16 = 277;
const TAG_ROWS_PER_STRIP: u16 = 278;
const TAG_STRIP_BYTE_COUNTS: u16 = 279;
const TAG_PLANAR_CONFIGURATION: u16 = 284;
const TAG_EXTRA_SAMPLES: u16 = 338;

const TYPE_SHORT: u16 = 3;
const TYPE_LONG: u16 = 4;

#[derive(Debug, Default, Clone, Copy)]
pub struct TiffEncoder;

impl Encoder for TiffEncoder {
    /// Gray input is converted to `Rgb8` (`GrayAlpha8` to `Rgba8`). Any
    /// non-image object or other `PixelFormat` is
    /// `UnsupportedFeature("tiff: only Rgb8 and Rgba8 input is supported")`.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        // `Object` has only the `Image` variant today, so this branch is
        // unreachable until `Object` gains a second variant.
        let image = obj.as_image().ok_or(Error::UnsupportedFeature(
            "tiff: only Rgb8 and Rgba8 input is supported",
        ))?;
        let format = match image.buffer.format {
            PixelFormat::Gray8 => PixelFormat::Rgb8,
            PixelFormat::GrayAlpha8 => PixelFormat::Rgba8,
            other => other,
        };
        let buffer = image.buffer.to_format(format)?;
        encode_image(buffer.width, buffer.height, buffer.format, &buffer.data)
    }
}

/// `Corrupt("dimensions: zero")`, `Corrupt("tiff: image too large")` or
/// `Corrupt("tiff: pixel data size mismatch")`.
pub(crate) fn encode_image(
    width: u32,
    height: u32,
    format: PixelFormat,
    data: &[u8],
) -> Result<Vec<u8>> {
    if width == 0 || height == 0 {
        return Err(Error::Corrupt("dimensions: zero"));
    }
    let samples = match format {
        PixelFormat::Rgb8 => 3u32,
        PixelFormat::Rgba8 => 4,
        _ => {
            return Err(Error::UnsupportedFeature(
                "tiff: only Rgb8 and Rgba8 input is supported",
            ))
        }
    };
    let pixel_count = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(u64::from(samples)))
        .ok_or(Error::Corrupt("tiff: image too large"))?;
    if pixel_count > u64::from(u32::MAX) {
        return Err(Error::Corrupt("tiff: image too large"));
    }
    let expected = ImageBuffer::expected_len(width, height, format)
        .ok_or(Error::Corrupt("tiff: pixel data size mismatch"))?;
    if data.len() != expected {
        return Err(Error::Corrupt("tiff: pixel data size mismatch"));
    }
    let width_short = u16::try_from(width).map_err(|_| Error::Corrupt("tiff: image too large"))?;
    let height_short =
        u16::try_from(height).map_err(|_| Error::Corrupt("tiff: image too large"))?;
    let pixel_bytes = pixel_count as u32;
    let (bits_offset, pixels_offset, entry_count) = if samples == 3 {
        (BITS_OFFSET_RGB8, PIXELS_OFFSET_RGB8, 10u16)
    } else {
        (BITS_OFFSET_RGBA8, PIXELS_OFFSET_RGBA8, 11u16)
    };
    let total = pixels_offset
        .checked_add(pixel_bytes)
        .ok_or(Error::Corrupt("tiff: image too large"))?;
    let mut out = Vec::with_capacity(total as usize);

    out.extend_from_slice(b"II");
    push_u16(&mut out, 42);
    push_u32(&mut out, 8);
    push_u16(&mut out, entry_count);

    push_entry(
        &mut out,
        TAG_IMAGE_WIDTH,
        TYPE_SHORT,
        1,
        u32::from(width_short),
    );
    push_entry(
        &mut out,
        TAG_IMAGE_LENGTH,
        TYPE_SHORT,
        1,
        u32::from(height_short),
    );
    push_entry(
        &mut out,
        TAG_BITS_PER_SAMPLE,
        TYPE_SHORT,
        samples,
        bits_offset,
    );
    push_entry(&mut out, TAG_COMPRESSION, TYPE_SHORT, 1, 1);
    push_entry(&mut out, TAG_PHOTOMETRIC, TYPE_SHORT, 1, 2);
    push_entry(&mut out, TAG_STRIP_OFFSETS, TYPE_LONG, 1, pixels_offset);
    push_entry(&mut out, TAG_SAMPLES_PER_PIXEL, TYPE_SHORT, 1, samples);
    push_entry(
        &mut out,
        TAG_ROWS_PER_STRIP,
        TYPE_LONG,
        1,
        u32::from(height_short),
    );
    push_entry(&mut out, TAG_STRIP_BYTE_COUNTS, TYPE_LONG, 1, pixel_bytes);
    push_entry(&mut out, TAG_PLANAR_CONFIGURATION, TYPE_SHORT, 1, 1);
    if samples == 4 {
        push_entry(&mut out, TAG_EXTRA_SAMPLES, TYPE_SHORT, 1, 2);
    }
    push_u32(&mut out, 0);

    for _ in 0..samples {
        push_u16(&mut out, 8);
    }
    out.extend_from_slice(data);

    debug_assert_eq!(out.len(), total as usize);
    Ok(out)
}

fn push_entry(out: &mut Vec<u8>, tag: u16, field_type: u16, count: u32, value: u32) {
    push_u16(out, tag);
    push_u16(out, field_type);
    push_u32(out, count);
    push_u32(out, value);
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::TiffDecoder;
    use midas_core::{DecodeContext, Decoder, Image, Limits};

    fn encode_object(width: u32, height: u32, format: PixelFormat, data: Vec<u8>) -> Vec<u8> {
        let buffer = ImageBuffer::new(width, height, format, data).expect("buffer");
        let object = Object::Image(Image::new(buffer));
        TiffEncoder
            .encode(&object, &EncodeOptions::default())
            .expect("encode")
    }

    fn entry_value(bytes: &[u8], tag: u16) -> Option<u32> {
        let count = u16::from_le_bytes([bytes[8], bytes[9]]);
        for index in 0..usize::from(count) {
            let base = 10 + index * 12;
            let candidate = u16::from_le_bytes([bytes[base], bytes[base + 1]]);
            if candidate == tag {
                return Some(u32::from_le_bytes([
                    bytes[base + 8],
                    bytes[base + 9],
                    bytes[base + 10],
                    bytes[base + 11],
                ]));
            }
        }
        None
    }

    fn entry_tags(bytes: &[u8]) -> Vec<u16> {
        let count = u16::from_le_bytes([bytes[8], bytes[9]]);
        (0..usize::from(count))
            .map(|index| {
                let base = 10 + index * 12;
                u16::from_le_bytes([bytes[base], bytes[base + 1]])
            })
            .collect()
    }

    /// Independent byte-for-byte picture of the pinned IFD layout.
    fn expected_ifd(entries: &[(u16, u16, u32, u32)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"II");
        out.extend_from_slice(&42u16.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for &(tag, field_type, count, value) in entries {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&field_type.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&0u32.to_le_bytes());
        out
    }

    fn expected_rgb8_ifd() -> Vec<u8> {
        expected_ifd(&[
            (256, 3, 1, 2),
            (257, 3, 1, 2),
            (258, 3, 3, 134),
            (259, 3, 1, 1),
            (262, 3, 1, 2),
            (273, 4, 1, 140),
            (277, 3, 1, 3),
            (278, 4, 1, 2),
            (279, 4, 1, 12),
            (284, 3, 1, 1),
        ])
    }

    fn expected_rgba8_ifd() -> Vec<u8> {
        expected_ifd(&[
            (256, 3, 1, 2),
            (257, 3, 1, 2),
            (258, 3, 4, 146),
            (259, 3, 1, 1),
            (262, 3, 1, 2),
            (273, 4, 1, 154),
            (277, 3, 1, 4),
            (278, 4, 1, 2),
            (279, 4, 1, 16),
            (284, 3, 1, 1),
            (338, 3, 1, 2),
        ])
    }

    #[test]
    fn writes_exact_rgb8_header_and_ifd() {
        let bytes = encode_object(2, 2, PixelFormat::Rgb8, vec![0; 12]);
        let expected = expected_rgb8_ifd();
        assert_eq!(expected.len(), 134);
        assert_eq!(&bytes[..134], expected.as_slice());
        assert_eq!(&bytes[134..140], &[8, 0, 8, 0, 8, 0]);
        assert_eq!(entry_value(&bytes, TAG_IMAGE_WIDTH), Some(2));
        assert_eq!(entry_value(&bytes, TAG_IMAGE_LENGTH), Some(2));
        assert_eq!(entry_value(&bytes, TAG_COMPRESSION), Some(1));
        assert_eq!(entry_value(&bytes, TAG_PHOTOMETRIC), Some(2));
        assert_eq!(entry_value(&bytes, TAG_PLANAR_CONFIGURATION), Some(1));
        assert_eq!(u32::from_le_bytes(bytes[130..134].try_into().unwrap()), 0);
    }

    #[test]
    fn rgb8_places_bits_at_134_and_pixels_at_140() {
        let pixels: Vec<u8> = (0..12).collect();
        let bytes = encode_object(2, 2, PixelFormat::Rgb8, pixels.clone());
        assert_eq!(entry_value(&bytes, TAG_BITS_PER_SAMPLE), Some(134));
        assert_eq!(entry_value(&bytes, TAG_STRIP_OFFSETS), Some(140));
        assert_eq!(entry_value(&bytes, TAG_STRIP_BYTE_COUNTS), Some(12));
        assert_eq!(bytes.len(), 140 + 12);
        assert_eq!(&bytes[140..], pixels.as_slice());
    }

    #[test]
    fn writes_exact_rgba8_header_and_ifd() {
        let pixels: Vec<u8> = (0..16).collect();
        let bytes = encode_object(2, 2, PixelFormat::Rgba8, pixels.clone());
        let expected = expected_rgba8_ifd();
        assert_eq!(expected.len(), 146);
        assert_eq!(&bytes[..146], expected.as_slice());
        assert_eq!(&bytes[146..154], &[8, 0, 8, 0, 8, 0, 8, 0]);
        assert_eq!(u16::from_le_bytes(bytes[8..10].try_into().unwrap()), 11);
        assert_eq!(entry_value(&bytes, TAG_BITS_PER_SAMPLE), Some(146));
        assert_eq!(entry_value(&bytes, TAG_STRIP_OFFSETS), Some(154));
        assert_eq!(entry_value(&bytes, TAG_SAMPLES_PER_PIXEL), Some(4));
        assert_eq!(entry_value(&bytes, TAG_EXTRA_SAMPLES), Some(2));
        assert_eq!(entry_value(&bytes, TAG_STRIP_BYTE_COUNTS), Some(16));
        assert_eq!(bytes.len(), 154 + 16);
        assert_eq!(&bytes[154..], pixels.as_slice());
    }

    #[test]
    fn entry_tags_are_ascending() {
        let rgb = encode_object(1, 1, PixelFormat::Rgb8, vec![0; 3]);
        assert_eq!(
            entry_tags(&rgb),
            vec![256, 257, 258, 259, 262, 273, 277, 278, 279, 284]
        );
        let rgba = encode_object(1, 1, PixelFormat::Rgba8, vec![0; 4]);
        assert_eq!(
            entry_tags(&rgba),
            vec![256, 257, 258, 259, 262, 273, 277, 278, 279, 284, 338]
        );
    }

    #[test]
    fn rows_are_top_down() {
        let pixels = vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let bytes = encode_object(2, 2, PixelFormat::Rgb8, pixels.clone());
        assert_eq!(&bytes[140..], pixels.as_slice());
    }

    #[test]
    fn is_deterministic() {
        let first = encode_object(3, 3, PixelFormat::Rgba8, (0..36).collect());
        let second = encode_object(3, 3, PixelFormat::Rgba8, (0..36).collect());
        assert_eq!(first, second);
    }

    #[test]
    fn gray8_is_written_as_rgb8() {
        let buffer = ImageBuffer::new(1, 1, PixelFormat::Gray8, vec![7]).expect("buffer");
        let object = Object::Image(Image::new(buffer));
        let bytes = TiffEncoder
            .encode(&object, &EncodeOptions::default())
            .expect("gray encodes");
        assert_eq!(bytes, encode_object(1, 1, PixelFormat::Rgb8, vec![7, 7, 7]));
    }

    #[test]
    fn rejects_zero_dimensions() {
        assert!(matches!(
            encode_image(0, 1, PixelFormat::Rgb8, &[]),
            Err(Error::Corrupt("dimensions: zero"))
        ));
    }

    #[test]
    fn rejects_pixel_count_above_u32() {
        assert!(matches!(
            encode_image(65536, 65536, PixelFormat::Rgba8, &[]),
            Err(Error::Corrupt("tiff: image too large"))
        ));
    }

    #[test]
    fn rejects_size_mismatch() {
        assert!(matches!(
            encode_image(2, 2, PixelFormat::Rgb8, &[0; 11]),
            Err(Error::Corrupt("tiff: pixel data size mismatch"))
        ));
    }

    #[test]
    fn round_trips_rgb8_through_the_decoder() {
        let (width, height) = (3u32, 5u32);
        let mut source = Vec::new();
        for y in 0..height {
            for x in 0..width {
                source.extend_from_slice(&[
                    (x * 40 + y * 3) as u8,
                    (y * 50 + x * 2) as u8,
                    ((x + y) * 30) as u8,
                ]);
            }
        }
        let bytes = encode_object(width, height, PixelFormat::Rgb8, source.clone());
        let object = TiffDecoder
            .decode(&bytes, &DecodeContext::new(&Limits::default()))
            .expect("decode our tiff");
        let image = object.as_image().expect("image");
        assert_eq!((image.buffer.width, image.buffer.height), (width, height));
        let expected: Vec<u8> = source
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect();
        assert_eq!(image.buffer.data, expected);
    }

    #[test]
    fn round_trips_rgba8_through_the_decoder() {
        let (width, height) = (3u32, 5u32);
        let source: Vec<u8> = (0..width * height * 4)
            .map(|value| (value % 251) as u8)
            .collect();
        let bytes = encode_object(width, height, PixelFormat::Rgba8, source.clone());
        let object = TiffDecoder
            .decode(&bytes, &DecodeContext::new(&Limits::default()))
            .expect("decode our tiff");
        assert_eq!(object.as_image().expect("image").buffer.data, source);
    }
}
