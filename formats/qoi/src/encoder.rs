//! QOI encoder: the reference encoder's op choice, so output matches `qoi.h`.

use midas_core::{
    ColorSpace, EncodeOptions, Encoder, Error, ImageBuffer, Limits, Object, PixelFormat, Result,
};

use crate::header::{
    hash, END_MARKER, HEADER_LEN, MAGIC, MAX_RUN, OP_DIFF, OP_INDEX, OP_LUMA, OP_RGB, OP_RGBA,
    OP_RUN,
};

#[derive(Debug, Default, Clone, Copy)]
pub struct QoiEncoder;

impl Encoder for QoiEncoder {
    /// Formats with alpha (`Rgba8`, `GrayAlpha8`) are written as 4 channels
    /// from `Rgba8`, the rest as 3 channels from `Rgb8`. The colorspace byte is
    /// 1 for `ColorSpace::LinearSrgb`, else 0.
    ///
    /// `UnsupportedFormat` for a non-image `Object`; the `check_dimensions`
    /// errors of `Limits::default()`, checked before any conversion, so every
    /// file written is one our decoder opens with default limits (and within
    /// `qoi.h`'s 400 Mpx cap); `to_format`'s size-mismatch error.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let image = obj.as_image().ok_or(Error::UnsupportedFormat)?;
        Limits::default().check_dimensions(image.buffer.width, image.buffer.height)?;
        let format = match image.buffer.format {
            PixelFormat::Rgba8 | PixelFormat::GrayAlpha8 => PixelFormat::Rgba8,
            _ => PixelFormat::Rgb8,
        };
        let buffer = image.buffer.to_format(format)?;
        let colorspace = u8::from(image.color == ColorSpace::LinearSrgb);
        Ok(encode_buffer(&buffer, colorspace))
    }
}

/// `buffer` is `Rgba8` or `Rgb8` with a matching data length.
fn encode_buffer(buffer: &ImageBuffer, colorspace: u8) -> Vec<u8> {
    let channels = buffer.format.bytes_per_pixel();
    let mut out = Vec::with_capacity(HEADER_LEN + buffer.data.len() + END_MARKER.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&buffer.width.to_be_bytes());
    out.extend_from_slice(&buffer.height.to_be_bytes());
    out.extend_from_slice(&[channels as u8, colorspace]);

    let mut index = [[0u8; 4]; 64];
    let mut prev = [0u8, 0, 0, 255];
    let mut run = 0u8;
    for chunk in buffer.data.chunks_exact(channels) {
        let mut px = [0, 0, 0, 255];
        px[..channels].copy_from_slice(chunk);
        if px == prev {
            run += 1;
            if run == MAX_RUN {
                out.push(OP_RUN | (run - 1));
                run = 0;
            }
            continue;
        }
        if run > 0 {
            out.push(OP_RUN | (run - 1));
            run = 0;
        }
        let slot = hash(px);
        if index[slot] == px {
            out.push(OP_INDEX | slot as u8);
        } else {
            index[slot] = px;
            if px[3] != prev[3] {
                out.extend_from_slice(&[OP_RGBA, px[0], px[1], px[2], px[3]]);
            } else {
                let delta = |channel: usize| px[channel].wrapping_sub(prev[channel]) as i8;
                let (dr, dg, db) = (delta(0), delta(1), delta(2));
                let (dr_dg, db_dg) = (dr.wrapping_sub(dg), db.wrapping_sub(dg));
                let small = -2..=1;
                if small.contains(&dr) && small.contains(&dg) && small.contains(&db) {
                    let bits = (((dr + 2) as u8) << 4) | (((dg + 2) as u8) << 2) | (db + 2) as u8;
                    out.push(OP_DIFF | bits);
                } else if (-32..=31).contains(&dg)
                    && (-8..=7).contains(&dr_dg)
                    && (-8..=7).contains(&db_dg)
                {
                    out.push(OP_LUMA | (dg + 32) as u8);
                    out.push((((dr_dg + 8) as u8) << 4) | (db_dg + 8) as u8);
                } else {
                    out.extend_from_slice(&[OP_RGB, px[0], px[1], px[2]]);
                }
            }
        }
        prev = px;
    }
    if run > 0 {
        out.push(OP_RUN | (run - 1));
    }
    out.extend_from_slice(&END_MARKER);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::QoiDecoder;
    use midas_core::{DecodeContext, Decoder, Image};

    fn encode_image(image: Image) -> Result<Vec<u8>> {
        QoiEncoder.encode(&Object::Image(image), &EncodeOptions::default())
    }

    fn encode(width: u32, height: u32, format: PixelFormat, data: &[u8]) -> Vec<u8> {
        let buffer = ImageBuffer::new(width, height, format, data.to_vec()).unwrap();
        encode_image(Image::new(buffer)).expect("encode")
    }

    /// Header for `width` x 1, then `ops`, then the end marker.
    fn expected(width: u32, channels: u8, ops: &[u8]) -> Vec<u8> {
        let mut bytes = b"qoif".to_vec();
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&1u32.to_be_bytes());
        bytes.extend_from_slice(&[channels, 0]);
        bytes.extend_from_slice(ops);
        bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
        bytes
    }

    fn decode(bytes: &[u8]) -> Image {
        let object = QoiDecoder
            .decode(bytes, &DecodeContext::new(&Limits::default()))
            .expect("decode our qoi");
        object.as_image().expect("image object").clone()
    }

    #[test]
    fn op_run_covers_the_start_pixel_and_splits_at_62() {
        // 63 copies of the start pixel (0, 0, 0): a run of 62 (0xFD), then 1 (0xC0).
        let file = encode(63, 1, PixelFormat::Rgb8, &[0; 63 * 3]);
        assert_eq!(file, expected(63, 3, &[0xFD, 0xC0]));
    }

    #[test]
    fn op_index_reuses_a_seen_pixel() {
        // (10, 20, 30, 255) hashes to slot 9.
        let pixels = [10, 20, 30, 200, 100, 50, 10, 20, 30];
        let file = encode(3, 1, PixelFormat::Rgb8, &pixels);
        assert_eq!(
            file,
            expected(3, 3, &[0xFE, 10, 20, 30, 0xFE, 200, 100, 50, 0x09])
        );
    }

    #[test]
    fn op_diff_takes_deltas_in_minus_2_to_1() {
        // From (0, 0, 0): +1, 0, -1 is 0b01_11_10_01; then -2, -2, -2 is 0x40.
        let pixels = [1, 0, 255, 255, 254, 253];
        let file = encode(2, 1, PixelFormat::Rgb8, &pixels);
        assert_eq!(file, expected(2, 3, &[0x79, 0x40]));
    }

    #[test]
    fn op_luma_takes_green_relative_deltas() {
        // (dg, dr - dg, db - dg): (20, 5, -3), then both range ends,
        // (-32, -8, 7) and (31, 7, -8).
        let pixels = [25, 20, 17, 241, 244, 248, 23, 19, 15];
        let file = encode(3, 1, PixelFormat::Rgb8, &pixels);
        assert_eq!(file, expected(3, 3, &[0xB4, 0xD5, 0x80, 0x0F, 0xBF, 0xF0]));
    }

    #[test]
    fn op_rgb_when_one_delta_is_past_luma_range() {
        // One at a time: dr - dg = 8, db - dg = -9, dg = 32, dg = -33.
        let pixels = [8, 0, 0, 8, 0, 247, 40, 32, 23, 7, 255, 246];
        let file = encode(4, 1, PixelFormat::Rgb8, &pixels);
        let ops = [
            0xFE, 8, 0, 0, 0xFE, 8, 0, 247, 0xFE, 40, 32, 23, 0xFE, 7, 255, 246,
        ];
        assert_eq!(file, expected(4, 3, &ops));
    }

    #[test]
    fn leading_run_is_not_indexed_like_qoi_h() {
        // qoi.h only indexes pixels it does not code as a run, so the start
        // pixel seen again later is RGB, not INDEX 53.
        let pixels = [0, 0, 0, 100, 100, 100, 0, 0, 0];
        let file = encode(3, 1, PixelFormat::Rgb8, &pixels);
        let ops = [0xC0, 0xFE, 100, 100, 100, 0xFE, 0, 0, 0];
        assert_eq!(file, expected(3, 3, &ops));
        assert_eq!(decode(&file).buffer.data, pixels);
    }

    #[test]
    fn op_rgba_when_alpha_changes() {
        // Same RGB as the start pixel but alpha 4, then a small delta at alpha 4.
        let pixels = [0, 0, 0, 4, 1, 1, 1, 4];
        let file = encode(2, 1, PixelFormat::Rgba8, &pixels);
        assert_eq!(file, expected(2, 4, &[0xFF, 0, 0, 0, 4, 0x7F]));
    }

    #[test]
    fn writes_the_colorspace_byte() {
        let buffer = ImageBuffer::new(1, 1, PixelFormat::Rgb8, vec![0; 3]).unwrap();
        let mut image = Image::new(buffer);
        image.color = ColorSpace::LinearSrgb;
        assert_eq!(encode_image(image.clone()).unwrap()[13], 1);
        image.color = ColorSpace::Srgb;
        assert_eq!(encode_image(image).unwrap()[13], 0);
        let gray = ImageBuffer::new(1, 1, PixelFormat::Gray8, vec![0]).unwrap();
        assert_eq!(encode_image(Image::new(gray)).unwrap()[13], 0);
    }

    #[test]
    fn every_pixel_format_round_trips() {
        let (width, height) = (7u32, 5u32);
        let pixels = (width * height) as usize;
        let ramp = |len: usize| -> Vec<u8> { (0..len).map(|i| (i * 37 % 251) as u8).collect() };
        for (format, channels, decoded) in [
            (PixelFormat::Rgba8, 4, PixelFormat::Rgba8),
            (PixelFormat::GrayAlpha8, 4, PixelFormat::Rgba8),
            (PixelFormat::Rgb8, 3, PixelFormat::Rgb8),
            (PixelFormat::Gray8, 3, PixelFormat::Rgb8),
        ] {
            let source = ramp(pixels * format.bytes_per_pixel());
            let buffer = ImageBuffer::new(width, height, format, source).unwrap();
            let mut image = Image::new(buffer.clone());
            image.color = ColorSpace::LinearSrgb;
            let file = encode_image(image).unwrap();
            assert_eq!(file[12], channels, "{format:?}");
            let back = decode(&file);
            assert_eq!(back.color, ColorSpace::LinearSrgb, "{format:?}");
            assert_eq!(
                back.buffer,
                buffer.to_format(decoded).unwrap().into_owned(),
                "{format:?}"
            );
        }
    }

    #[test]
    fn is_deterministic() {
        let pixels: Vec<u8> = (0..=255).collect();
        let first = encode(8, 8, PixelFormat::Rgba8, &pixels);
        assert_eq!(first, encode(8, 8, PixelFormat::Rgba8, &pixels));
    }

    #[test]
    fn rejects_dimensions_over_the_default_limits_before_converting() {
        // Empty data would be a size mismatch; the limit check comes first.
        for (width, height, message) in [(u32::MAX, 1, "dimension"), (16_384, 16_384, "pixels")] {
            let buffer = ImageBuffer {
                width,
                height,
                format: PixelFormat::Gray8,
                data: Vec::new(),
            };
            assert!(matches!(
                encode_image(Image::new(buffer)),
                Err(Error::LimitExceeded(m)) if m == message
            ));
        }
        let zero = ImageBuffer {
            width: 0,
            height: 1,
            format: PixelFormat::Rgb8,
            data: Vec::new(),
        };
        assert!(matches!(
            encode_image(Image::new(zero)),
            Err(Error::Corrupt("dimensions: zero"))
        ));
    }

    #[test]
    fn rejects_a_buffer_whose_data_does_not_match() {
        let buffer = ImageBuffer {
            width: 2,
            height: 2,
            format: PixelFormat::Rgb8,
            data: vec![0; 11],
        };
        assert!(matches!(
            encode_image(Image::new(buffer)),
            Err(Error::Corrupt("image buffer: size mismatch"))
        ));
    }
}
