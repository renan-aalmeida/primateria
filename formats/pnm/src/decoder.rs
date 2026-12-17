//! PNM decoder: the first image of a P1-P7 file, every sample scaled to 8 bits.

use primateria_core::{DecodeContext, Decoder, Error, Image, ImageBuffer, Object, Result};

use crate::header::{parse_header, Cursor, TRUNCATED};

/// Decodes PBM, PGM, PPM and PAM into `Gray8`, `GrayAlpha8`, `Rgb8` or
/// `Rgba8`, honouring `Limits` before allocating. Bytes after the first image
/// are ignored.
///
/// Returns the header errors of `parse_header`, core's
/// `Corrupt("dimensions: zero")`, `LimitExceeded("dimension")` and
/// `LimitExceeded("pixels")`, plus `Corrupt("pnm: truncated")` for a short
/// raster, `Corrupt("pnm: invalid number")`, `Corrupt("pnm: invalid bit")`
/// and `Corrupt("pnm: sample exceeds maxval")`.
#[derive(Debug, Default, Clone, Copy)]
pub struct PnmDecoder;

impl Decoder for PnmDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let header = parse_header(input)?;
        limits.check_dimensions(header.width, header.height)?;
        let count = ImageBuffer::expected_len(header.width, header.height, header.format)
            .ok_or(Error::LimitExceeded("pixels"))?;
        let raster = input.get(header.data_start..).unwrap_or_default();
        let data = match header.magic {
            b'1' => plain_bits(raster, count)?,
            b'4' => raw_bits(raster, header.width, header.height, count)?,
            b'2' | b'3' => plain_samples(raster, count, header.maxval)?,
            _ => raw_samples(raster, count, header.maxval)?,
        };
        let buffer = ImageBuffer::new(header.width, header.height, header.format, data)?;
        Ok(Object::Image(Image::new(buffer)))
    }
}

/// The nearest 8-bit level, halves rounding up: `(v * 255 + maxval / 2) / maxval`.
fn scale(value: u32, maxval: u32) -> Result<u8> {
    if value > maxval {
        return Err(Error::Corrupt("pnm: sample exceeds maxval"));
    }
    // The header holds maxval to 1..=65535, so this cannot overflow or divide
    // by zero, and the quotient is at most 255.
    Ok(((value * 255 + maxval / 2) / maxval) as u8)
}

/// P1: one `0` or `1` per pixel, whitespace optional; 1 is black.
fn plain_bits(raster: &[u8], count: usize) -> Result<Vec<u8>> {
    let mut cursor = Cursor::new(raster);
    (0..count)
        .map(|_| match cursor.next_byte() {
            Some(b'0') => Ok(255),
            Some(b'1') => Ok(0),
            Some(_) => Err(Error::Corrupt("pnm: invalid bit")),
            None => Err(TRUNCATED),
        })
        .collect()
}

/// P4: rows padded to whole bytes, most significant bit first; 1 is black.
fn raw_bits(raster: &[u8], width: u32, height: u32, count: usize) -> Result<Vec<u8>> {
    let (width, height) = (width as usize, height as usize);
    let stride = width.div_ceil(8);
    let rows = stride
        .checked_mul(height)
        .and_then(|len| raster.get(..len))
        .ok_or(TRUNCATED)?;
    let mut out = Vec::with_capacity(count);
    for y in 0..height {
        for x in 0..width {
            let byte = *rows.get(y * stride + x / 8).ok_or(TRUNCATED)?;
            out.push(if (byte << (x % 8)) & 0x80 == 0 {
                255
            } else {
                0
            });
        }
    }
    Ok(out)
}

/// P2, P3: decimal samples separated by whitespace or comments.
fn plain_samples(raster: &[u8], count: usize, maxval: u32) -> Result<Vec<u8>> {
    let mut cursor = Cursor::new(raster);
    (0..count)
        .map(|_| scale(cursor.number()?, maxval))
        .collect()
}

/// P5, P6, P7: one byte per sample up to maxval 255, else two, big-endian.
fn raw_samples(raster: &[u8], count: usize, maxval: u32) -> Result<Vec<u8>> {
    if maxval <= 255 {
        let bytes = raster.get(..count).ok_or(TRUNCATED)?;
        // Already 8-bit: `scale` would divide every sample to return it unchanged.
        if maxval == 255 {
            return Ok(bytes.to_vec());
        }
        bytes
            .iter()
            .map(|&value| scale(u32::from(value), maxval))
            .collect()
    } else {
        let bytes = count
            .checked_mul(2)
            .and_then(|len| raster.get(..len))
            .ok_or(TRUNCATED)?;
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| scale(u32::from(u16::from_be_bytes(pair)), maxval))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use primateria_core::{ColorSpace, Limits, PixelFormat};

    fn decode(input: &[u8]) -> Result<Image> {
        decode_with(input, &Limits::default())
    }

    fn decode_with(input: &[u8], limits: &Limits) -> Result<Image> {
        let object = PnmDecoder.decode(input, &DecodeContext::new(limits))?;
        Ok(object.as_image().expect("image object").clone())
    }

    fn pixels(input: &[u8]) -> (PixelFormat, Vec<u8>) {
        let image = decode(input).expect("decode");
        (image.buffer.format, image.buffer.data)
    }

    fn corrupt(input: &[u8]) -> &'static str {
        match decode(input) {
            Err(Error::Corrupt(message)) => message,
            other => panic!("{input:?}: {other:?}"),
        }
    }

    #[test]
    fn scale_matches_a_hand_computed_table() {
        for (value, maxval, expected) in [
            (0, 1, 0),
            (1, 1, 255),
            (0, 255, 0),
            (128, 255, 128),
            (255, 255, 255),
            (1, 15, 17),         // (255 + 7) / 15 = 17.46
            (8, 15, 136),        // (2040 + 7) / 15 = 136.47
            (7, 14, 128),        // 127.5 exactly: halves round up
            (10, 100, 26),       // (2550 + 50) / 100 = 26: 25.5 rounds up
            (1, 1000, 0),        // (255 + 500) / 1000 = 0.755
            (2, 1000, 1),        // (510 + 500) / 1000 = 1.01
            (500, 1000, 128),    // (127500 + 500) / 1000 = 128
            (998, 1000, 254),    // (254490 + 500) / 1000 = 254.99
            (999, 1000, 255),    // (254745 + 500) / 1000 = 255.245
            (128, 65535, 0),     // (32640 + 32767) / 65535 = 0.998
            (129, 65535, 1),     // (32895 + 32767) / 65535 = 1.002
            (32767, 65535, 127), // 8388352 / 65535 = 127.998
            (32768, 65535, 128), // 8388607 / 65535 = 128.002
            (65535, 65535, 255),
        ] {
            assert_eq!(scale(value, maxval).unwrap(), expected, "{value}/{maxval}");
        }
        assert!(scale(16, 15).is_err());
    }

    #[test]
    fn plain_pbm_digits_need_no_whitespace_and_one_is_black() {
        let (format, data) = pixels(b"P1\n3 2\n100# comment in the raster\n0\t1\r1");
        assert_eq!(format, PixelFormat::Gray8);
        assert_eq!(data, [0, 255, 255, 255, 0, 0]);
    }

    #[test]
    fn raw_pbm_rows_are_padded_msb_first_and_one_is_black() {
        // 10 wide: two bytes per row, the low 6 bits of each second byte unused.
        let (format, data) = pixels(b"P4\n10 2\n\x80\x40\x7F\xBF");
        assert_eq!(format, PixelFormat::Gray8);
        #[rustfmt::skip]
        let expected = [
            0, 255, 255, 255, 255, 255, 255, 255, 255, 0,
            255, 0, 0, 0, 0, 0, 0, 0, 0, 255,
        ];
        assert_eq!(data, expected);
    }

    #[test]
    fn plain_samples_are_scaled_and_may_hold_comments() {
        let (format, data) = pixels(b"P2 3 1 15\n0 #c\n8\t15\n");
        assert_eq!(format, PixelFormat::Gray8);
        assert_eq!(data, [0, 136, 255]);
        let (format, data) = pixels(b"P3 1 2 100 10 30 50\n70 90 100");
        assert_eq!(format, PixelFormat::Rgb8);
        assert_eq!(data, [26, 77, 128, 179, 230, 255]);
    }

    #[test]
    fn a_comment_right_after_a_number_ends_it() {
        // `image` reads this width as 43 (it drops the newline with the
        // comment); libnetpbm and Primateria read 4, then 3.
        let image = decode(b"P2 4# comment\n3 255\n0 0 0 0 0 0 0 0 0 0 0 0").unwrap();
        assert_eq!((image.buffer.width, image.buffer.height), (4, 3));
    }

    #[test]
    fn raw_samples_use_two_big_endian_bytes_above_maxval_255() {
        let (_, data) = pixels(b"P5 3 1 65535\n\x00\x80\x00\x81\xFF\xFF");
        assert_eq!(data, [0, 1, 255]);
        let (_, data) = pixels(b"P5 3 1 1000\n\x00\x02\x01\xF4\x03\xE8");
        assert_eq!(data, [1, 128, 255]);
        let (_, data) = pixels(b"P5 2 1 256\n\x01\x00\x00\x80");
        assert_eq!(data, [255, 128]);
        let (_, data) = pixels(b"P5 2 1 255\n\x01\xFE");
        assert_eq!(data, [1, 254]);
    }

    #[test]
    fn pam_tuple_types_give_their_pixel_formats() {
        let header = |depth: u32, tupltype: &str| {
            format!("P7\nWIDTH 1\nHEIGHT 1\nDEPTH {depth}\nMAXVAL 1\n{tupltype}ENDHDR\n")
        };
        for (depth, tupltype, raster, format, data) in [
            (
                1,
                "TUPLTYPE BLACKANDWHITE\n",
                &[1][..],
                PixelFormat::Gray8,
                &[255][..],
            ),
            (1, "", &[0], PixelFormat::Gray8, &[0]),
            (
                2,
                "TUPLTYPE GRAYSCALE_ALPHA\n",
                &[1, 0],
                PixelFormat::GrayAlpha8,
                &[255, 0],
            ),
            (
                3,
                "TUPLTYPE RGB\n",
                &[1, 0, 1],
                PixelFormat::Rgb8,
                &[255, 0, 255],
            ),
            (4, "", &[0, 1, 0, 1], PixelFormat::Rgba8, &[0, 255, 0, 255]),
        ] {
            let input = [header(depth, tupltype).as_bytes(), raster].concat();
            assert_eq!(pixels(&input), (format, data.to_vec()), "{tupltype}");
        }
    }

    #[test]
    fn colour_space_follows_the_pixel_format() {
        for (input, color) in [
            (&b"P1 1 1 0"[..], ColorSpace::Gray),
            (b"P5 1 1 255\n\x00", ColorSpace::Gray),
            (b"P6 1 1 255\n\x00\x00\x00", ColorSpace::Srgb),
            (
                b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 2\nMAXVAL 255\nENDHDR\n\x00\x00",
                ColorSpace::Gray,
            ),
        ] {
            assert_eq!(decode(input).unwrap().color, color, "{input:?}");
        }
    }

    #[test]
    fn decodes_the_first_of_concatenated_images() {
        let (format, data) = pixels(b"P5 2 1 255\n\x01\x02P6 1 1 255\n\x03\x04\x05");
        assert_eq!((format, data), (PixelFormat::Gray8, vec![1, 2]));
        let (format, data) = pixels(b"P2 2 1 255 1 2\nP2 1 1 255 3\n");
        assert_eq!((format, data), (PixelFormat::Gray8, vec![1, 2]));
    }

    #[test]
    fn a_sample_above_maxval_is_corrupt() {
        for input in [
            &b"P2 1 1 15\n16"[..],
            b"P3 1 1 100\n0 0 101",
            b"P5 1 1 100\n\x65",
            b"P6 1 1 1000\n\x00\x00\x00\x00\x03\xE9",
            b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 1\nMAXVAL 1\nENDHDR\n\x02",
        ] {
            assert_eq!(corrupt(input), "pnm: sample exceeds maxval", "{input:?}");
        }
    }

    #[test]
    fn bad_plain_tokens_are_corrupt() {
        assert_eq!(corrupt(b"P1 2 1\n02"), "pnm: invalid bit");
        assert_eq!(corrupt(b"P2 2 1 255\n1 x"), "pnm: invalid number");
        assert_eq!(corrupt(b"P2 2 1 255\n1 -2"), "pnm: invalid number");
        assert_eq!(
            corrupt(b"P2 1 1 255\n99999999999999999999\n"),
            "pnm: invalid number"
        );
    }

    #[test]
    fn a_short_raster_is_corrupt() {
        for input in [
            &b"P1 2 2\n101"[..],
            b"P1 2 2\n1 0 1 ",
            b"P2 2 1 255\n1",
            b"P2 2 1 255\n1 #2",
            b"P3 1 1 255\n1 2",
            b"P4 9 2\n\x00\x00\x00",
            b"P5 2 2 255\n\x00\x00\x00",
            b"P5 2 1 65535\n\x00\x00\x00",
            b"P6 1 1 255\n\x00\x00",
            b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nENDHDR\n\x00\x00\x00",
        ] {
            assert_eq!(corrupt(input), "pnm: truncated", "{input:?}");
        }
    }

    #[test]
    fn huge_dimensions_are_rejected_by_the_limits() {
        assert!(matches!(
            decode(b"P6 100000 1 255\n"),
            Err(Error::LimitExceeded("dimension"))
        ));
        assert!(matches!(
            decode(b"P5 16384 16384 255\n"),
            Err(Error::LimitExceeded("pixels"))
        ));
        let small = Limits {
            max_input_bytes: 1024,
            max_dimension: 4,
            max_pixels: 16,
            ..Limits::default()
        };
        assert!(matches!(
            decode_with(b"P1 5 1 00000", &small),
            Err(Error::LimitExceeded("dimension"))
        ));
        assert!(matches!(
            decode_with(&[b"P5 1 1 255\n".as_slice(), &[0; 1024]].concat(), &small),
            Err(Error::LimitExceeded("input bytes"))
        ));
    }

    #[test]
    fn huge_dimensions_without_limits_fail_before_allocating() {
        // A buffer of u32::MAX squared bytes cannot be allocated: reaching an
        // allocation would abort the test instead of returning an error.
        let unlimited = Limits {
            max_input_bytes: usize::MAX,
            max_dimension: u32::MAX,
            max_pixels: u64::MAX,
            ..Limits::default()
        };
        for input in [
            &b"P1 4294967295 4294967295 0"[..],
            b"P2 4294967295 4294967295 255 0",
            b"P4 4294967295 4294967295\n\x00",
            b"P5 4294967295 4294967295 255\n\x00",
            b"P5 4294967295 4294967295 65535\n\x00",
            b"P7\nWIDTH 4294967295\nHEIGHT 4294967295\nDEPTH 1\nMAXVAL 255\nENDHDR\n\x00",
        ] {
            assert!(
                matches!(
                    decode_with(input, &unlimited),
                    Err(Error::Corrupt("pnm: truncated"))
                ),
                "{input:?}"
            );
        }
        // Three bytes per pixel overflows the buffer size itself.
        assert!(matches!(
            decode_with(b"P6 4294967295 4294967295 255\n\x00", &unlimited),
            Err(Error::LimitExceeded("pixels"))
        ));
    }
}
