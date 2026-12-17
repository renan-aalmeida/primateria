//! QOI decoder: the reference decoder's op loop, with every read checked.

use primateria_core::{
    ColorSpace, DecodeContext, Decoder, Error, Image, ImageBuffer, Object, PixelFormat, Result,
};

use crate::header::{
    hash, parse_header, HEADER_LEN, MAX_RUN, OP_DIFF, OP_INDEX, OP_LUMA, OP_RGB, OP_RGBA, OP_RUN,
};

/// Decodes QOI into `Rgba8` (4 channels) or `Rgb8` (3 channels), with
/// `ColorSpace::Srgb` for colorspace 0 and `ColorSpace::LinearSrgb` for 1.
///
/// The end marker is not checked, and bytes after the last pixel are ignored:
/// the reference `qoi.h` and ffmpeg never read it, so requiring it would
/// reject files they open, and the pixel count already bounds the stream.
///
/// Errors: the `parse_header` ones; core's `check_input_len` and
/// `check_dimensions` ones; `Corrupt("qoi: truncated data")` when the input
/// ends before the last pixel; `Corrupt("qoi: run overflows image")` when a
/// run goes past the last pixel.
#[derive(Debug, Default, Clone, Copy)]
pub struct QoiDecoder;

impl Decoder for QoiDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let header = parse_header(input)?;
        let (width, height) = (header.width, header.height);
        limits.check_dimensions(width, height)?;
        let ops = &input[HEADER_LEN..];
        // Each op yields at most 62 pixels, so a stream this short cannot fill
        // the image: reject it before allocating.
        if ops.len() as u64 * u64::from(MAX_RUN) < u64::from(width) * u64::from(height) {
            return Err(Error::Corrupt("qoi: truncated data"));
        }
        let format = if header.channels == 4 {
            PixelFormat::Rgba8
        } else {
            PixelFormat::Rgb8
        };
        let len = ImageBuffer::expected_len(width, height, format)
            .ok_or(Error::LimitExceeded("pixels"))?;
        // A constant channel count lets each pixel be a fixed-size copy.
        let data = if header.channels == 4 {
            decode_ops::<4>(ops, len)?
        } else {
            decode_ops::<3>(ops, len)?
        };

        let mut image = Image::new(ImageBuffer::new(width, height, format, data)?);
        image.color = if header.colorspace == 1 {
            ColorSpace::LinearSrgb
        } else {
            ColorSpace::Srgb
        };
        Ok(Object::Image(image))
    }
}

/// The op stream to `len` bytes of `N`-channel pixels. Each op is matched as
/// a slice pattern, so one length check covers all its bytes; an op cut short
/// by the end of the input matches nothing and is `truncated data`.
fn decode_ops<const N: usize>(mut ops: &[u8], len: usize) -> Result<Vec<u8>> {
    let mut data = vec![0u8; len];
    let mut pixels = data.as_chunks_mut::<N>().0;
    let mut index = [[0u8; 4]; 64];
    // The stream always carries alpha; 3-channel output drops it per pixel.
    let mut px = [0u8, 0, 0, 255];
    while let [out, rest @ ..] = pixels {
        pixels = rest;
        match *ops {
            [OP_RGB, r, g, b, ref tail @ ..] => {
                px[..3].copy_from_slice(&[r, g, b]);
                ops = tail;
            }
            [OP_RGBA, r, g, b, a, ref tail @ ..] => {
                px = [r, g, b, a];
                ops = tail;
            }
            [tag @ OP_INDEX..OP_DIFF, ref tail @ ..] => {
                px = index[usize::from(tag & 0x3F)];
                ops = tail;
            }
            [tag @ OP_DIFF..OP_LUMA, ref tail @ ..] => {
                px[0] = px[0].wrapping_add((tag >> 4) & 3).wrapping_sub(2);
                px[1] = px[1].wrapping_add((tag >> 2) & 3).wrapping_sub(2);
                px[2] = px[2].wrapping_add(tag & 3).wrapping_sub(2);
                ops = tail;
            }
            [tag @ OP_LUMA..OP_RUN, second, ref tail @ ..] => {
                let vg = (tag & 0x3F).wrapping_sub(32);
                px[0] = px[0]
                    .wrapping_add(vg)
                    .wrapping_add(second >> 4)
                    .wrapping_sub(8);
                px[1] = px[1].wrapping_add(vg);
                px[2] = px[2]
                    .wrapping_add(vg)
                    .wrapping_add(second & 0x0F)
                    .wrapping_sub(8);
                ops = tail;
            }
            // Up to OP_RGB: a cut-short RGB or RGBA op is not a run.
            [tag @ OP_RUN..OP_RGB, ref tail @ ..] => {
                let more = usize::from(tag & 0x3F);
                if more > pixels.len() {
                    return Err(Error::Corrupt("qoi: run overflows image"));
                }
                index[hash(px)] = px;
                let value = first::<N>(px);
                *out = value;
                let (run, rest) = pixels.split_at_mut(more);
                run.fill(value);
                pixels = rest;
                ops = tail;
                continue;
            }
            _ => return Err(Error::Corrupt("qoi: truncated data")),
        }
        // Like the reference decoder, every op (runs included) updates the index.
        index[hash(px)] = px;
        *out = first::<N>(px);
    }
    Ok(data)
}

/// The first `N` (3 or 4) channels of `px`.
fn first<const N: usize>(px: [u8; 4]) -> [u8; N] {
    std::array::from_fn(|i| px[i])
}

#[cfg(test)]
mod tests {
    use super::*;
    use primateria_core::Limits;

    fn qoi(width: u32, height: u32, channels: u8, colorspace: u8, ops: &[u8]) -> Vec<u8> {
        let mut bytes = b"qoif".to_vec();
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[channels, colorspace]);
        bytes.extend_from_slice(ops);
        bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
        bytes
    }

    fn decode_with(bytes: &[u8], limits: &Limits) -> Result<Image> {
        let object = QoiDecoder.decode(bytes, &DecodeContext::new(limits))?;
        Ok(object.as_image().expect("image object").clone())
    }

    fn decode(bytes: &[u8]) -> Result<Image> {
        decode_with(bytes, &Limits::default())
    }

    fn rgba(bytes: &[u8]) -> Vec<u8> {
        let image = decode(bytes).expect("decode");
        assert_eq!(image.buffer.format, PixelFormat::Rgba8);
        image.buffer.data
    }

    #[test]
    fn op_rgb_keeps_alpha() {
        let file = qoi(2, 1, 4, 0, &[0xFF, 1, 2, 3, 4, 0xFE, 5, 6, 7]);
        assert_eq!(rgba(&file), [1, 2, 3, 4, 5, 6, 7, 4]);
    }

    #[test]
    fn op_index_reads_the_slot() {
        // A = (10, 20, 30, 255) hashes to 9; B = (200, 100, 50, 255).
        let file = qoi(3, 1, 4, 0, &[0xFE, 10, 20, 30, 0xFE, 200, 100, 50, 0x09]);
        assert_eq!(
            rgba(&file),
            [10, 20, 30, 255, 200, 100, 50, 255, 10, 20, 30, 255]
        );
    }

    #[test]
    fn op_index_sees_pixels_from_runs() {
        // Per the spec every pixel seen is indexed, a leading run of the start
        // pixel (0, 0, 0, 255) included: INDEX 53 is that pixel.
        let file = qoi(4, 1, 4, 0, &[0xC1, 0xFE, 1, 2, 3, 0x35]);
        assert_eq!(
            rgba(&file),
            [0, 0, 0, 255, 0, 0, 0, 255, 1, 2, 3, 255, 0, 0, 0, 255]
        );
    }

    #[test]
    fn op_index_slots_start_as_transparent_black() {
        assert_eq!(rgba(&qoi(1, 1, 4, 0, &[0x00])), [0, 0, 0, 0]);
    }

    #[test]
    fn op_diff_applies_biased_deltas_with_wraparound() {
        // 0b01_11_10_01: dr = +1, dg = 0, db = -1 from (0, 0, 0, 255).
        let file = qoi(2, 1, 4, 0, &[0x79, 0x40]);
        // Second op 0x40: dr = dg = db = -2.
        assert_eq!(rgba(&file), [1, 0, 255, 255, 255, 254, 253, 255]);
    }

    #[test]
    fn op_luma_applies_green_relative_deltas() {
        // dg = 20 (0xB4), dr - dg = 5 and db - dg = -3 (0xD5).
        let file = qoi(1, 1, 4, 0, &[0xB4, 0xD5]);
        assert_eq!(rgba(&file), [25, 20, 17, 255]);
        // dg = -32, dr - dg = -8, db - dg = 7, wrapping below zero.
        let file = qoi(1, 1, 4, 0, &[0x80, 0x0F]);
        assert_eq!(rgba(&file), [216, 224, 231, 255]);
    }

    #[test]
    fn op_run_repeats_the_previous_pixel() {
        // A run first repeats the start pixel (0, 0, 0, 255).
        let file = qoi(4, 1, 4, 0, &[0xC1, 0xFE, 9, 8, 7, 0xC0]);
        assert_eq!(
            rgba(&file),
            [0, 0, 0, 255, 0, 0, 0, 255, 9, 8, 7, 255, 9, 8, 7, 255]
        );
    }

    #[test]
    fn three_channels_decode_to_rgb8_without_alpha() {
        let image = decode(&qoi(2, 1, 3, 0, &[0xFF, 1, 2, 3, 4, 0xC0])).unwrap();
        assert_eq!(image.buffer.format, PixelFormat::Rgb8);
        assert_eq!(image.buffer.data, [1, 2, 3, 1, 2, 3]);
    }

    #[test]
    fn colorspace_byte_selects_the_color_space() {
        assert_eq!(
            decode(&qoi(1, 1, 4, 0, &[0xC0])).unwrap().color,
            ColorSpace::Srgb
        );
        assert_eq!(
            decode(&qoi(1, 1, 3, 1, &[0xC0])).unwrap().color,
            ColorSpace::LinearSrgb
        );
    }

    #[test]
    fn end_marker_and_trailing_bytes_are_optional() {
        let full = qoi(1, 1, 4, 0, &[0xC0]);
        let bare = &full[..HEADER_LEN + 1];
        assert_eq!(decode(bare).unwrap(), decode(&full).unwrap());
        let mut trailing = full.clone();
        trailing.extend_from_slice(b"junk");
        assert_eq!(decode(&trailing).unwrap(), decode(&full).unwrap());
    }

    #[test]
    fn run_past_the_last_pixel_is_corrupt() {
        // Run of 3 into a 2-pixel image, alone and after one pixel.
        for ops in [&[0xC2][..], &[0xFE, 1, 2, 3, 0xC1]] {
            assert!(matches!(
                decode(&qoi(2, 1, 4, 0, ops)),
                Err(Error::Corrupt("qoi: run overflows image"))
            ));
        }
        // A maximal run (62) into 61 pixels.
        assert!(matches!(
            decode(&qoi(61, 1, 3, 0, &[0xFD])),
            Err(Error::Corrupt("qoi: run overflows image"))
        ));
        // The same run exactly fills 62 pixels.
        assert!(decode(&qoi(62, 1, 3, 0, &[0xFD])).is_ok());
    }

    #[test]
    fn missing_pixels_are_truncated_data() {
        let mut file = qoi(3, 1, 4, 0, &[0xC1]);
        file.truncate(HEADER_LEN + 1);
        assert!(matches!(
            decode(&file),
            Err(Error::Corrupt("qoi: truncated data"))
        ));
        // A multi-byte op cut short, not read as a run.
        for op in [&[0xFF, 1, 2, 3, 4][..], &[0xFE, 1, 2, 3]] {
            let file = &qoi(1, 1, 4, 0, op)[..HEADER_LEN + 3];
            assert!(matches!(
                decode(file),
                Err(Error::Corrupt("qoi: truncated data"))
            ));
        }
    }

    #[test]
    fn huge_dimensions_are_rejected_by_default_limits() {
        let file = qoi(u32::MAX, u32::MAX, 4, 0, &[]);
        assert!(matches!(
            decode(&file),
            Err(Error::LimitExceeded("dimension"))
        ));
        let file = qoi(16_384, 16_384, 4, 0, &[]);
        assert!(matches!(decode(&file), Err(Error::LimitExceeded("pixels"))));
        let file = qoi(0, 1, 4, 0, &[]);
        assert!(matches!(
            decode(&file),
            Err(Error::Corrupt("dimensions: zero"))
        ));
    }

    #[test]
    fn short_stream_is_rejected_before_allocating() {
        // Limits that allow 2^40 pixels: allocating them would abort the test.
        let limits = Limits {
            max_input_bytes: usize::MAX,
            max_dimension: u32::MAX,
            max_pixels: u64::MAX,
            ..Limits::default()
        };
        let file = qoi(1 << 20, 1 << 20, 4, 0, &[0xFD; 64]);
        assert!(matches!(
            decode_with(&file, &limits),
            Err(Error::Corrupt("qoi: truncated data"))
        ));
    }

    #[test]
    fn header_errors_pass_through() {
        assert!(matches!(
            decode(b"qoif"),
            Err(Error::Corrupt("qoi: truncated data"))
        ));
        assert!(matches!(
            decode(b"PNG"),
            Err(Error::Corrupt("qoi: bad signature"))
        ));
        assert!(matches!(
            decode(&qoi(1, 1, 2, 0, &[0xC0])),
            Err(Error::Corrupt("qoi: invalid channels"))
        ));
    }

    #[test]
    fn oversized_input_is_rejected() {
        let limits = Limits {
            max_input_bytes: 22,
            ..Limits::default()
        };
        let file = qoi(1, 1, 4, 0, &[0xC0]);
        assert_eq!(file.len(), 23);
        assert!(matches!(
            decode_with(&file, &limits),
            Err(Error::LimitExceeded("input bytes"))
        ));
    }
}
