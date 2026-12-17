//! Encoder: one deterministic shape — 32-bpp `BITMAPV4HEADER` `BI_BITFIELDS`.

use primateria_core::{
    EncodeOptions, Encoder, Error, ImageBuffer, Metadata, Object, PixelFormat, Result,
};

/// Length of `BITMAPFILEHEADER`.
pub(crate) const FILE_HEADER_LEN: u32 = 14;
/// Length of `BITMAPV4HEADER`.
pub(crate) const V4_HEADER_LEN: u32 = 108;
/// Length of the redundant RGB mask block after the V4 header.
pub(crate) const MASK_BLOCK_LEN: u32 = 12;
/// `bfOffBits`: file header + V4 header + mask block.
pub(crate) const PIXELS_OFFSET: u32 = 134;
/// `bV4CSType` for `LCS_sRGB`, little-endian `'sRGB'`.
pub(crate) const LCS_SRGB: u32 = 0x7352_4742;

#[derive(Debug, Default, Clone, Copy)]
pub struct BmpEncoder;

impl Encoder for BmpEncoder {
    /// `UnsupportedFormat` for a non-image `Object`; otherwise converts the
    /// input to `Rgba8` and returns the `encode_rgba8` errors. `meta.dpi`
    /// sets the pixels per metre; ICC and EXIF have no place in this header.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let image = obj.image()?;
        let buffer = image.buffer.to_format(PixelFormat::Rgba8)?;
        encode_rgba8(buffer.width, buffer.height, &buffer.data, &image.meta)
    }
}

/// Format-agnostic core, kept `pub(crate)` so tests can hit the dimension and
/// size-mismatch paths that `ImageBuffer` cannot construct.
///
/// `Corrupt("dimensions: zero")` for a zero axis;
/// `LimitExceeded("bmp: dimension")` when a dimension exceeds `i32::MAX` or a
/// byte count does not fit `u32`; `Corrupt("bmp: pixel data size mismatch")`
/// when `data.len() != width * height * 4`.
pub(crate) fn encode_rgba8(
    width: u32,
    height: u32,
    data: &[u8],
    meta: &Metadata,
) -> Result<Vec<u8>> {
    if width == 0 || height == 0 {
        return Err(Error::Corrupt("dimensions: zero"));
    }
    let bi_width = i32::try_from(width).map_err(|_| Error::LimitExceeded("bmp: dimension"))?;
    let bi_height = i32::try_from(height).map_err(|_| Error::LimitExceeded("bmp: dimension"))?;
    let expected = ImageBuffer::expected_len(width, height, PixelFormat::Rgba8)
        .ok_or(Error::Corrupt("bmp: pixel data size mismatch"))?;
    if data.len() != expected {
        return Err(Error::Corrupt("bmp: pixel data size mismatch"));
    }
    let pixel_bytes =
        u32::try_from(expected).map_err(|_| Error::LimitExceeded("bmp: dimension"))?;
    let file_size = PIXELS_OFFSET
        .checked_add(pixel_bytes)
        .ok_or(Error::LimitExceeded("bmp: dimension"))?;

    let mut out = Vec::with_capacity(file_size as usize);

    out.extend_from_slice(b"BM");
    push_u32(&mut out, file_size);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u32(&mut out, PIXELS_OFFSET);

    push_u32(&mut out, V4_HEADER_LEN);
    push_i32(&mut out, bi_width);
    push_i32(&mut out, bi_height);
    push_u16(&mut out, 1);
    push_u16(&mut out, 32);
    push_u32(&mut out, 3);
    push_u32(&mut out, pixel_bytes);
    // dpi / 0.0254 pixels per metre.
    let per_metre = |dpi: f32| (f64::from(dpi) / 0.0254).round().min(f64::from(i32::MAX)) as i32;
    let (x, y) = match meta.dpi {
        Some((x, y)) if x >= 0.5 && y >= 0.5 => (per_metre(x), per_metre(y)),
        // 0 is "not given": inventing 72 dpi would surface as real DPI later.
        _ => (0, 0),
    };
    push_i32(&mut out, x);
    push_i32(&mut out, y);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0x00FF_0000);
    push_u32(&mut out, 0x0000_FF00);
    push_u32(&mut out, 0x0000_00FF);
    push_u32(&mut out, 0xFF00_0000);
    push_u32(&mut out, LCS_SRGB);
    out.extend_from_slice(&[0u8; 48]);

    push_u32(&mut out, 0x00FF_0000);
    push_u32(&mut out, 0x0000_FF00);
    push_u32(&mut out, 0x0000_00FF);

    debug_assert_eq!(
        out.len(),
        (FILE_HEADER_LEN + V4_HEADER_LEN + MASK_BLOCK_LEN) as usize
    );

    let width = width as usize;
    for row in (0..height as usize).rev() {
        for x in 0..width {
            let offset = (row * width + x) * 4;
            out.extend_from_slice(&[
                data[offset + 2],
                data[offset + 1],
                data[offset],
                data[offset + 3],
            ]);
        }
    }
    Ok(out)
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_i32(out: &mut Vec<u8>, value: i32) {
    out.extend_from_slice(&value.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::BmpDecoder;
    use primateria_core::{DecodeContext, Decoder, Image, Limits};

    fn encode(width: u32, height: u32, data: Vec<u8>) -> Vec<u8> {
        let buffer = ImageBuffer::rgba8(width, height, data).unwrap();
        let obj = Object::Image(Image::new(buffer));
        BmpEncoder
            .encode(&obj, &EncodeOptions::default())
            .expect("encode")
    }

    fn le_u16(bytes: &[u8], offset: usize) -> u16 {
        u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
    }

    fn le_u32(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    #[test]
    fn dpi_round_trips_through_pels_per_metre() {
        let mut image = Image::new(ImageBuffer::rgba8(1, 1, vec![1, 2, 3, 255]).unwrap());
        image.meta.dpi = Some((300.0, 150.0));
        let bmp = BmpEncoder
            .encode(&Object::Image(image), &EncodeOptions::default())
            .unwrap();
        assert_eq!((le_u32(&bmp, 38), le_u32(&bmp, 42)), (11811, 5906));
        let object = BmpDecoder
            .decode(&bmp, &DecodeContext::new(&Limits::default()))
            .unwrap();
        // Whole pixels per metre: within half of one, 0.0127 dpi.
        let (x, y) = object.as_image().unwrap().meta.dpi.unwrap();
        assert!(
            (x - 300.0).abs() < 0.0127 && (y - 150.0).abs() < 0.0127,
            "{x} {y}"
        );

        let plain = encode(1, 1, vec![1, 2, 3, 255]);
        let object = BmpDecoder
            .decode(&plain, &DecodeContext::new(&Limits::default()))
            .unwrap();
        assert_eq!(object.as_image().unwrap().meta.dpi, None);
    }

    #[test]
    fn writes_exact_file_header() {
        let bmp = encode(2, 2, vec![0; 16]);
        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(le_u32(&bmp, 2), 134 + 2 * 2 * 4);
        assert_eq!(le_u16(&bmp, 6), 0);
        assert_eq!(le_u16(&bmp, 8), 0);
        assert_eq!(le_u32(&bmp, 10), 134);
        assert_eq!(bmp.len(), 150);
    }

    #[test]
    fn writes_exact_v4_header() {
        let bmp = encode(2, 2, vec![0; 16]);
        let mut expected = Vec::with_capacity(108);
        expected.extend_from_slice(&108u32.to_le_bytes());
        expected.extend_from_slice(&2i32.to_le_bytes());
        expected.extend_from_slice(&2i32.to_le_bytes());
        expected.extend_from_slice(&1u16.to_le_bytes());
        expected.extend_from_slice(&32u16.to_le_bytes());
        expected.extend_from_slice(&3u32.to_le_bytes());
        expected.extend_from_slice(&16u32.to_le_bytes());
        // No DPI: pixels per metre 0, "not given".
        expected.extend_from_slice(&0i32.to_le_bytes());
        expected.extend_from_slice(&0i32.to_le_bytes());
        expected.extend_from_slice(&0u32.to_le_bytes());
        expected.extend_from_slice(&0u32.to_le_bytes());
        expected.extend_from_slice(&0x00FF_0000u32.to_le_bytes());
        expected.extend_from_slice(&0x0000_FF00u32.to_le_bytes());
        expected.extend_from_slice(&0x0000_00FFu32.to_le_bytes());
        expected.extend_from_slice(&0xFF00_0000u32.to_le_bytes());
        expected.extend_from_slice(&LCS_SRGB.to_le_bytes());
        expected.extend_from_slice(&[0u8; 48]);
        assert_eq!(expected.len(), 108);
        assert_eq!(&bmp[14..122], expected.as_slice());
        assert!(bmp[74..122].iter().all(|&byte| byte == 0));
    }

    #[test]
    fn writes_trailing_mask_block() {
        let bmp = encode(1, 1, vec![0; 4]);
        assert_eq!(&bmp[122..126], &0x00FF_0000u32.to_le_bytes());
        assert_eq!(&bmp[126..130], &0x0000_FF00u32.to_le_bytes());
        assert_eq!(&bmp[130..134], &0x0000_00FFu32.to_le_bytes());
    }

    #[test]
    fn writes_bottom_up_bgra() {
        let pixels = vec![
            1, 2, 3, 4, // top-left
            5, 6, 7, 8, // top-right
            9, 10, 11, 12, // bottom-left
            13, 14, 15, 16, // bottom-right
        ];
        let bmp = encode(2, 2, pixels);
        assert_eq!(
            &bmp[134..],
            &[
                11, 10, 9, 12, // bottom-left
                15, 14, 13, 16, // bottom-right
                3, 2, 1, 4, // top-left
                7, 6, 5, 8, // top-right
            ]
        );
    }

    #[test]
    fn preserves_alpha() {
        let pixels = vec![1, 1, 1, 0, 2, 2, 2, 1, 3, 3, 3, 128, 4, 4, 4, 255];
        let bmp = encode(4, 1, pixels);
        assert_eq!(bmp[137], 0);
        assert_eq!(bmp[141], 1);
        assert_eq!(bmp[145], 128);
        assert_eq!(bmp[149], 255);
    }

    #[test]
    fn one_pixel_image() {
        let bmp = encode(1, 1, vec![1, 2, 3, 4]);
        assert_eq!(bmp.len(), 138);
    }

    #[test]
    fn rgb8_is_written_as_opaque_rgba8() {
        let buffer = ImageBuffer::new(1, 1, PixelFormat::Rgb8, vec![1, 2, 3]).unwrap();
        let obj = Object::Image(Image::new(buffer));
        let bmp = BmpEncoder.encode(&obj, &EncodeOptions::default()).unwrap();
        assert_eq!(bmp, encode(1, 1, vec![1, 2, 3, 255]));
    }

    #[test]
    fn rejects_size_mismatch() {
        assert!(matches!(
            encode_rgba8(2, 2, &[0; 15], &Metadata::default()),
            Err(Error::Corrupt("bmp: pixel data size mismatch"))
        ));
    }

    #[test]
    fn rejects_zero_dimensions() {
        assert!(matches!(
            encode_rgba8(0, 1, &[], &Metadata::default()),
            Err(Error::Corrupt("dimensions: zero"))
        ));
    }

    #[test]
    fn rejects_dimension_above_i32_max() {
        assert!(matches!(
            encode_rgba8(2_147_483_648, 1, &[], &Metadata::default()),
            Err(Error::LimitExceeded("bmp: dimension"))
        ));
    }

    #[test]
    fn is_deterministic() {
        let first = encode(4, 4, (0..64).collect());
        let second = encode(4, 4, (0..64).collect());
        assert_eq!(first, second);
    }

    #[test]
    fn round_trips_through_the_decoder() {
        let (width, height) = (3u32, 5u32);
        let mut source = Vec::new();
        for y in 0..height {
            for x in 0..width {
                source.extend_from_slice(&[
                    (x * 40 + y * 3) as u8,
                    (y * 50 + x * 2) as u8,
                    ((x + y) * 30) as u8,
                    (x * 60 + y * 10) as u8,
                ]);
            }
        }
        let bmp = encode(width, height, source.clone());
        let object = BmpDecoder
            .decode(&bmp, &DecodeContext::new(&Limits::default()))
            .expect("decode our bmp");
        let image = object.as_image().expect("image object");
        assert_eq!(image.buffer.width, width);
        assert_eq!(image.buffer.height, height);
        assert_eq!(image.buffer.data, source);
    }
}
