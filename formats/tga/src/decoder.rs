//! TGA decoder: colour map, RLE, pixel conversion and the four origins.

use std::borrow::Cow;

use primateria_core::{
    DecodeContext, Decoder, Error, Image, ImageBuffer, Object, PixelFormat, Result,
};

use crate::header::{attributes_type, parse, Header, Kind};

/// Decodes image types 1, 2, 3, 9, 10 and 11 into `Rgb8`/`Rgba8` (colour) or
/// `Gray8`/`GrayAlpha8` (grey), honouring `Limits` before allocating.
///
/// Errors: those of the header (see `header::parse`), core's
/// `LimitExceeded("input bytes" | "dimension" | "pixels")`,
/// `Corrupt("tga: truncated data")` (image ID or colour map),
/// `Corrupt("tga: truncated pixel data")`,
/// `Corrupt("tga: colour map index out of range")` and
/// `Corrupt("tga: RLE packet overflows the image")`.
#[derive(Debug, Default, Clone, Copy)]
pub struct TgaDecoder;

const TOO_BIG: Error = Error::LimitExceeded("pixels");
const TRUNCATED_PIXELS: Error = Error::Corrupt("tga: truncated pixel data");

impl Decoder for TgaDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let header = parse(input)?;
        limits.check_dimensions(header.width, header.height)?;

        let alpha = has_alpha(&header, attributes_type(input));
        let format = match (header.kind, alpha) {
            (Kind::Gray, false) => PixelFormat::Gray8,
            (Kind::Gray, true) => PixelFormat::GrayAlpha8,
            (_, false) => PixelFormat::Rgb8,
            (_, true) => PixelFormat::Rgba8,
        };
        let palette = match header.kind {
            Kind::ColorMapped => read_palette(input, &header, alpha)?,
            _ => Vec::new(),
        };
        let data = input
            .get(header.data_offset..)
            .ok_or(Error::Corrupt("tga: truncated data"))?;

        let pixels = usize::try_from(u64::from(header.width) * u64::from(header.height))
            .map_err(|_| TOO_BIG)?;
        let bpp = header.bytes_per_pixel();
        let raw_len = pixels.checked_mul(bpp).ok_or(TOO_BIG)?;
        let raw = if header.rle {
            Cow::Owned(decode_rle(data, pixels, bpp)?)
        } else {
            Cow::Borrowed(data.get(..raw_len).ok_or(TRUNCATED_PIXELS)?)
        };

        let out_len =
            ImageBuffer::expected_len(header.width, header.height, format).ok_or(TOO_BIG)?;
        let channels = format.bytes_per_pixel();
        // Pixels in file order first, then `orient` puts them upright.
        let mut out = match (header.kind, bpp, channels) {
            // 24-bit to RGB and 32-bit to RGBA: only blue and red trade places.
            (Kind::TrueColor, 3, 3) => swap_red_blue::<3>(raw.into_owned()),
            (Kind::TrueColor, 4, 4) => swap_red_blue::<4>(raw.into_owned()),
            _ => {
                let mut out = vec![0u8; out_len];
                for (dst, bytes) in out.chunks_exact_mut(channels).zip(raw.chunks_exact(bpp)) {
                    let rgba = match header.kind {
                        Kind::ColorMapped => lookup(&palette, header.map_first, bytes[0])?,
                        Kind::TrueColor => color(bytes, alpha)?,
                        Kind::Gray => gray(bytes, alpha)?,
                    };
                    let pixel = if format == PixelFormat::GrayAlpha8 {
                        [rgba[0], rgba[3], 0, 0]
                    } else {
                        rgba
                    };
                    dst.copy_from_slice(&pixel[..channels]);
                }
                out
            }
        };
        orient(
            &mut out,
            header.width as usize * channels,
            channels,
            &header,
        );

        let buffer = ImageBuffer::new(header.width, header.height, format, out)?;
        Ok(Object::Image(Image::new(buffer)))
    }
}

/// BGR(A) pixels of `N` bytes to RGB(A), in place.
fn swap_red_blue<const N: usize>(mut data: Vec<u8>) -> Vec<u8> {
    for pixel in data.as_chunks_mut::<N>().0 {
        pixel.swap(0, 2);
    }
    data
}

/// Rows of `row_len` bytes in file order to top-down, left-to-right.
fn orient(out: &mut [u8], row_len: usize, channels: usize, header: &Header) {
    if header.right_to_left {
        for row in out.chunks_exact_mut(row_len) {
            // Reversing the bytes reverses the pixels and each pixel's channels.
            row.reverse();
            for pixel in row.chunks_exact_mut(channels) {
                pixel.reverse();
            }
        }
    }
    if !header.top_down {
        let (top, bottom) = out.split_at_mut(out.len() / row_len / 2 * row_len);
        for (a, b) in top
            .chunks_exact_mut(row_len)
            .zip(bottom.rchunks_exact_mut(row_len))
        {
            a.swap_with_slice(b);
        }
    }
}

/// An extension area Attributes Type of 0-2 ("no alpha", "undefined, ignore",
/// "undefined, retain") drops alpha. Otherwise 32-bit pixels (or map entries)
/// and 16-bit grey use their alpha byte when the descriptor's alpha bits are
/// > 0, and 5-5-5 pixels use their attribute bit only when they are exactly 1.
fn has_alpha(header: &Header, attributes_type: Option<u8>) -> bool {
    if matches!(attributes_type, Some(0..=2)) {
        return false;
    }
    let bits = match header.kind {
        Kind::ColorMapped => header.map_entry_bits,
        _ => header.pixel_depth,
    };
    match (header.kind, bits) {
        (Kind::Gray, 16) | (Kind::TrueColor | Kind::ColorMapped, 32) => header.alpha_bits > 0,
        (Kind::TrueColor | Kind::ColorMapped, 15 | 16) => header.alpha_bits == 1,
        _ => false,
    }
}

/// The colour map as RGBA; `Corrupt("tga: truncated data")` when the image
/// ID or the map runs past the input.
fn read_palette(input: &[u8], header: &Header, alpha: bool) -> Result<Vec<[u8; 4]>> {
    input
        .get(header.map_offset..header.data_offset)
        .ok_or(Error::Corrupt("tga: truncated data"))?
        .chunks_exact(header.map_entry_bytes())
        .map(|entry| color(entry, alpha))
        .collect()
}

fn lookup(palette: &[[u8; 4]], first: u16, index: u8) -> Result<[u8; 4]> {
    usize::from(index)
        .checked_sub(usize::from(first))
        .and_then(|entry| palette.get(entry))
        .copied()
        .ok_or(Error::Corrupt("tga: colour map index out of range"))
}

/// A truecolour pixel or map entry: 5-5-5 plus attribute bit, BGR or BGRA.
fn color(bytes: &[u8], alpha: bool) -> Result<[u8; 4]> {
    Ok(match *bytes {
        [low, high] => {
            let value = u16::from_le_bytes([low, high]);
            let attribute = if value & 0x8000 != 0 { 255 } else { 0 };
            [
                five_to_eight(value >> 10),
                five_to_eight(value >> 5),
                five_to_eight(value),
                if alpha { attribute } else { 255 },
            ]
        }
        [b, g, r] => [r, g, b, 255],
        [b, g, r, a] => [r, g, b, if alpha { a } else { 255 }],
        _ => return Err(Error::Corrupt("tga: invalid pixel depth")),
    })
}

fn gray(bytes: &[u8], alpha: bool) -> Result<[u8; 4]> {
    Ok(match *bytes {
        [v] => [v, v, v, 255],
        [v, a] => [v, v, v, if alpha { a } else { 255 }],
        _ => return Err(Error::Corrupt("tga: invalid pixel depth")),
    })
}

/// The low five bits scaled to 0-255, rounded to nearest.
fn five_to_eight(value: u16) -> u8 {
    ((u32::from(value & 0x1F) * 255 + 15) / 31) as u8
}

/// Expands packets into `pixels * bpp` raw bytes. Packets may cross scanlines.
/// `Corrupt("tga: truncated pixel data")` when the input runs out;
/// `Corrupt("tga: RLE packet overflows the image")` past the last pixel.
fn decode_rle(data: &[u8], pixels: usize, bpp: usize) -> Result<Vec<u8>> {
    let total = pixels * bpp;
    // A packet of 1 + n bytes expands to at most 128 * n, so 128 bytes per
    // input byte is enough: a short input never allocates for a huge declared
    // size, and a real one never regrows.
    let mut out = Vec::with_capacity(total.min(data.len().saturating_mul(128)));
    let mut rest = data;
    while out.len() < total {
        let (&packet, tail) = rest.split_first().ok_or(TRUNCATED_PIXELS)?;
        let count = usize::from(packet & 0x7F) + 1;
        if out.len() + count * bpp > total {
            return Err(Error::Corrupt("tga: RLE packet overflows the image"));
        }
        let take = if packet & 0x80 != 0 { bpp } else { count * bpp };
        let bytes = tail.get(..take).ok_or(TRUNCATED_PIXELS)?;
        if packet & 0x80 != 0 {
            for _ in 0..count {
                out.extend_from_slice(bytes);
            }
        } else {
            out.extend_from_slice(bytes);
        }
        rest = &tail[take..];
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture_gen::TgaFile;
    use primateria_core::{ColorSpace, Limits};

    fn decode_with(bytes: &[u8], limits: &Limits) -> Result<Image> {
        let object = TgaDecoder.decode(bytes, &DecodeContext::new(limits))?;
        Ok(object.as_image().expect("image object").clone())
    }

    fn decode(bytes: &[u8]) -> Image {
        decode_with(bytes, &Limits::default()).expect("decode")
    }

    fn decode_error(bytes: &[u8]) -> Error {
        decode_with(bytes, &Limits::default()).expect_err("must fail")
    }

    fn assert_pixels(bytes: &[u8], format: PixelFormat, expected: &[u8]) {
        let image = decode(bytes);
        assert_eq!(image.buffer.format, format);
        assert_eq!(image.buffer.data, expected);
    }

    #[test]
    fn decodes_24_and_32_bit_truecolour() {
        let rgb = TgaFile::new(2, 24, 2, 1).data(&[3, 2, 1, 6, 5, 4]).build();
        assert_pixels(&rgb, PixelFormat::Rgb8, &[1, 2, 3, 4, 5, 6]);
        let rgba = TgaFile::new(2, 32, 2, 1)
            .descriptor(0x28)
            .data(&[3, 2, 1, 9, 6, 5, 4, 0])
            .build();
        assert_pixels(&rgba, PixelFormat::Rgba8, &[1, 2, 3, 9, 4, 5, 6, 0]);
    }

    #[test]
    fn thirty_two_bit_alpha_needs_alpha_bits() {
        let file = TgaFile::new(2, 32, 1, 1)
            .descriptor(0x20)
            .data(&[3, 2, 1, 9])
            .build();
        assert_pixels(&file, PixelFormat::Rgb8, &[1, 2, 3]);
    }

    #[test]
    fn five_bit_channels_scale_to_nearest() {
        for value in 0u16..32 {
            let expected = (f64::from(value) * 255.0 / 31.0).round() as u8;
            assert_eq!(five_to_eight(value), expected, "{value}");
        }
    }

    #[test]
    fn decodes_15_and_16_bit_truecolour() {
        // 0x7C00 red, 0x03E0 green, 0x001F blue, 0x8421 (1, 1, 1) + attribute.
        let data = [0x00, 0x7C, 0xE0, 0x03, 0x1F, 0x00, 0x21, 0x84];
        let opaque = [255, 0, 0, 0, 255, 0, 0, 0, 255, 8, 8, 8];
        for depth in [15, 16] {
            let file = TgaFile::new(2, depth, 4, 1).data(&data).build();
            assert_pixels(&file, PixelFormat::Rgb8, &opaque);
        }
    }

    #[test]
    fn attribute_bit_is_alpha_only_with_one_alpha_bit() {
        let data = [0x00, 0x7C, 0x00, 0xFC];
        let file = TgaFile::new(2, 16, 2, 1)
            .descriptor(0x21)
            .data(&data)
            .build();
        assert_pixels(&file, PixelFormat::Rgba8, &[255, 0, 0, 0, 255, 0, 0, 255]);
        for alpha_bits in [0, 2, 8] {
            let file = TgaFile::new(2, 16, 2, 1)
                .descriptor(0x20 | alpha_bits)
                .data(&data)
                .build();
            assert_pixels(&file, PixelFormat::Rgb8, &[255, 0, 0, 255, 0, 0]);
        }
    }

    #[test]
    fn decodes_grey_and_grey_alpha() {
        let gray = TgaFile::new(3, 8, 2, 1).data(&[7, 200]).build();
        assert_pixels(&gray, PixelFormat::Gray8, &[7, 200]);
        let gray_alpha = TgaFile::new(3, 16, 2, 1)
            .descriptor(0x28)
            .data(&[7, 1, 200, 2])
            .build();
        assert_pixels(&gray_alpha, PixelFormat::GrayAlpha8, &[7, 1, 200, 2]);
        let no_alpha_bits = TgaFile::new(3, 16, 2, 1)
            .descriptor(0x20)
            .data(&[7, 1, 200, 2])
            .build();
        assert_pixels(&no_alpha_bits, PixelFormat::Gray8, &[7, 200]);
    }

    #[test]
    fn colour_map_honours_first_entry_and_entry_sizes() {
        // Entries 5 and 6 of a map that starts at index 5.
        for (bits, entries, alpha_bits, format, expected) in [
            (
                24,
                vec![3, 2, 1, 6, 5, 4],
                0,
                PixelFormat::Rgb8,
                vec![4, 5, 6, 1, 2, 3],
            ),
            (
                32,
                vec![3, 2, 1, 7, 6, 5, 4, 8],
                8,
                PixelFormat::Rgba8,
                vec![4, 5, 6, 8, 1, 2, 3, 7],
            ),
            (
                16,
                vec![0x00, 0x7C, 0x1F, 0x80],
                1,
                PixelFormat::Rgba8,
                vec![0, 0, 255, 255, 255, 0, 0, 0],
            ),
            (
                15,
                vec![0x00, 0x7C, 0x1F, 0x80],
                0,
                PixelFormat::Rgb8,
                vec![0, 0, 255, 255, 0, 0],
            ),
        ] {
            let file = TgaFile::new(1, 8, 2, 1)
                .descriptor(0x20 | alpha_bits)
                .map(5, bits, &entries)
                .data(&[6, 5])
                .build();
            assert_pixels(&file, format, &expected);
        }
    }

    #[test]
    fn colour_map_index_outside_the_map_is_corrupt() {
        for index in [4, 7, 255] {
            let file = TgaFile::new(1, 8, 1, 1)
                .map(5, 24, &[0; 6])
                .data(&[index])
                .build();
            assert!(
                matches!(
                    decode_error(&file),
                    Error::Corrupt("tga: colour map index out of range")
                ),
                "index {index}"
            );
        }
    }

    #[test]
    fn truecolour_skips_an_unused_colour_map_and_the_image_id() {
        let file = TgaFile::new(2, 24, 1, 1)
            .id(b"hello")
            .map(0, 32, &[9; 8])
            .data(&[3, 2, 1])
            .build();
        assert_pixels(&file, PixelFormat::Rgb8, &[1, 2, 3]);
    }

    /// Pixels 1..=6 stored in file order for a 3x2 image; expected rows for
    /// each origin.
    #[test]
    fn handles_all_four_origins() {
        let data = [1, 2, 3, 4, 5, 6];
        for (descriptor, expected) in [
            (0x00, [4, 5, 6, 1, 2, 3]),
            (0x10, [6, 5, 4, 3, 2, 1]),
            (0x20, [1, 2, 3, 4, 5, 6]),
            (0x30, [3, 2, 1, 6, 5, 4]),
        ] {
            let file = TgaFile::new(3, 8, 3, 2)
                .descriptor(descriptor)
                .data(&data)
                .build();
            assert_pixels(&file, PixelFormat::Gray8, &expected);
        }
    }

    #[test]
    fn rle_runs_and_raw_packets_cross_scanlines() {
        // 3x2 top-left grey: run of 4 x 9, then 2 raw pixels.
        let file = TgaFile::new(11, 8, 3, 2)
            .data(&[0x83, 9, 0x01, 1, 2])
            .build();
        assert_pixels(&file, PixelFormat::Gray8, &[9, 9, 9, 9, 1, 2]);
    }

    #[test]
    fn rle_decodes_multi_byte_pixels() {
        let file = TgaFile::new(10, 24, 3, 1)
            .data(&[0x81, 3, 2, 1, 0x00, 6, 5, 4])
            .build();
        assert_pixels(&file, PixelFormat::Rgb8, &[1, 2, 3, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn rle_overflow_is_corrupt() {
        for data in [&[0x84, 9][..], &[0x04, 1, 2, 3, 4, 5], &[0x82, 9, 0x81, 9]] {
            let file = TgaFile::new(11, 8, 2, 2).data(data).build();
            assert!(
                matches!(
                    decode_error(&file),
                    Error::Corrupt("tga: RLE packet overflows the image")
                ),
                "{data:?}"
            );
        }
    }

    #[test]
    fn truncated_rle_is_corrupt() {
        for data in [&[0x83][..], &[0x81, 9], &[0x03, 1, 2, 3]] {
            let file = TgaFile::new(11, 8, 2, 2).data(data).build();
            assert!(
                matches!(
                    decode_error(&file),
                    Error::Corrupt("tga: truncated pixel data")
                ),
                "{data:?}"
            );
        }
    }

    #[test]
    fn truncated_id_map_or_pixels_is_corrupt() {
        let mut short_pixels = TgaFile::new(2, 24, 2, 1).data(&[0; 6]).build();
        short_pixels.pop();
        assert!(matches!(
            decode_error(&short_pixels),
            Error::Corrupt("tga: truncated pixel data")
        ));
        let mut short_map = TgaFile::new(1, 8, 1, 1).map(0, 24, &[0; 6]).build();
        short_map.truncate(18 + 5);
        assert!(matches!(
            decode_error(&short_map),
            Error::Corrupt("tga: truncated data")
        ));
        let mut short_id = TgaFile::new(2, 24, 1, 1).id(b"abc").build();
        short_id.truncate(19);
        assert!(matches!(
            decode_error(&short_id),
            Error::Corrupt("tga: truncated data")
        ));
    }

    #[test]
    fn extension_attributes_type_controls_alpha() {
        let file = |attributes| {
            TgaFile::new(2, 32, 1, 1)
                .descriptor(0x28)
                .data(&[3, 2, 1, 9])
                .extension(attributes)
                .build()
        };
        for attributes in [0, 1, 2] {
            assert_pixels(&file(attributes), PixelFormat::Rgb8, &[1, 2, 3]);
        }
        for attributes in [3, 4] {
            assert_pixels(&file(attributes), PixelFormat::Rgba8, &[1, 2, 3, 9]);
        }
        let footer_only = TgaFile::new(2, 32, 1, 1)
            .descriptor(0x28)
            .data(&[3, 2, 1, 9])
            .footer()
            .build();
        assert_pixels(&footer_only, PixelFormat::Rgba8, &[1, 2, 3, 9]);
    }

    #[test]
    fn checks_limits_before_allocating() {
        // 65535 x 65535 x 4 bytes would be 17 GB.
        for image_type in [2, 10] {
            let file = TgaFile::new(image_type, 32, 65535, 65535)
                .data(&[0xFF, 0, 0, 0, 0])
                .build();
            assert!(matches!(
                decode_error(&file),
                Error::LimitExceeded("dimension")
            ));
            let open = Limits {
                max_dimension: u32::MAX,
                max_pixels: u64::MAX,
                ..Limits::default()
            };
            assert!(matches!(
                decode_with(&file, &open),
                Err(Error::Corrupt("tga: truncated pixel data"))
            ));
        }
        let file = TgaFile::new(3, 8, 3, 1).data(&[0; 3]).build();
        let limits = Limits {
            max_dimension: 2,
            ..Limits::default()
        };
        assert!(matches!(
            decode_with(&file, &limits),
            Err(Error::LimitExceeded("dimension"))
        ));
        let limits = Limits {
            max_input_bytes: 10,
            ..Limits::default()
        };
        assert!(matches!(
            decode_with(&file, &limits),
            Err(Error::LimitExceeded("input bytes"))
        ));
    }

    #[test]
    fn colour_space_follows_the_pixel_format() {
        let gray = TgaFile::new(3, 8, 1, 1).data(&[1]).build();
        assert_eq!(decode(&gray).color, ColorSpace::Gray);
        let rgb = TgaFile::new(2, 24, 1, 1).data(&[1, 2, 3]).build();
        assert_eq!(decode(&rgb).color, ColorSpace::Srgb);
    }
}
