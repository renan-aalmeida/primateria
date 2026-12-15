//! Encoder: one deterministic shape, a single-image ICO holding a 32-bpp DIB.

use midas_core::{EncodeOptions, Encoder, Error, Object, PixelFormat, Result};

/// `ICONDIR` + one `ICONDIRENTRY`: where the DIB starts.
const DIB_OFFSET: u32 = 22;
/// `BITMAPINFOHEADER`.
const DIB_HEADER_LEN: u32 = 40;

/// Writes a single-image ICO: a 32-bpp `BI_RGB` BGRA DIB, its
/// `BITMAPINFOHEADER` height doubled, and an AND mask set where alpha is 0.
/// A PNG payload would need the PNG encoder, and format crates do not depend
/// on each other.
#[derive(Debug, Default, Clone, Copy)]
pub struct IcoEncoder;

impl Encoder for IcoEncoder {
    /// `UnsupportedFormat` for a non-image `Object`; `Corrupt("dimensions:
    /// zero")` for a zero axis; `UnsupportedFeature("ico: larger than
    /// 256x256")` past 256 on either axis. Any pixel format is converted to
    /// `Rgba8` first.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let image = obj.as_image().ok_or(Error::UnsupportedFormat)?;
        let buffer = image.buffer.to_format(PixelFormat::Rgba8)?;
        let (width, height) = (buffer.width, buffer.height);
        if width == 0 || height == 0 {
            return Err(Error::Corrupt("dimensions: zero"));
        }
        if width > 256 || height > 256 {
            return Err(Error::UnsupportedFeature("ico: larger than 256x256"));
        }
        // At most 256 x 256, so every size below fits a u32.
        let mask_stride = width.div_ceil(32) * 4;
        let bitmap_len = width * height * 4 + mask_stride * height;

        let mut out = Vec::with_capacity((DIB_OFFSET + DIB_HEADER_LEN + bitmap_len) as usize);
        for field in [0u16, 1, 1] {
            out.extend_from_slice(&field.to_le_bytes());
        }
        // A stored 0 means 256, which is what `as u8` gives.
        out.extend_from_slice(&[width as u8, height as u8, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(DIB_HEADER_LEN + bitmap_len).to_le_bytes());
        out.extend_from_slice(&DIB_OFFSET.to_le_bytes());

        out.extend_from_slice(&DIB_HEADER_LEN.to_le_bytes());
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&(height * 2).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        // Compression, image size, resolution, palette counts.
        for field in [0, bitmap_len, 0, 0, 0, 0] {
            out.extend_from_slice(&field.to_le_bytes());
        }

        let rows = buffer.data.chunks_exact(width as usize * 4).rev();
        for row in rows.clone() {
            for pixel in row.as_chunks::<4>().0 {
                out.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
            }
        }
        for row in rows {
            let mut bits = vec![0u8; mask_stride as usize];
            for (x, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
                if pixel[3] == 0 {
                    bits[x / 8] |= 0x80 >> (x % 8);
                }
            }
            out.extend_from_slice(&bits);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::IcoDecoder;
    use midas_core::{DecodeContext, Decoder, Image, ImageBuffer, Limits};

    fn encode_buffer(buffer: ImageBuffer) -> Result<Vec<u8>> {
        IcoEncoder.encode(
            &Object::Image(Image::new(buffer)),
            &EncodeOptions::default(),
        )
    }

    fn encode(width: u32, height: u32, data: Vec<u8>) -> Result<Vec<u8>> {
        encode_buffer(ImageBuffer::rgba8(width, height, data).unwrap())
    }

    fn gradient(width: u32, height: u32) -> Vec<u8> {
        (0..width * height)
            .flat_map(|i| {
                [
                    (i % 251) as u8,
                    (i / 7 % 256) as u8,
                    9,
                    (i * 13 % 256) as u8,
                ]
            })
            .collect()
    }

    #[test]
    fn writes_the_exact_bytes() {
        // Top row: red opaque, green clear. Bottom row: blue, white half-alpha.
        let data = vec![
            255, 0, 0, 255, 0, 255, 0, 0, 0, 0, 255, 128, 255, 255, 255, 128,
        ];
        let mut expected = vec![0, 0, 1, 0, 1, 0];
        expected.extend_from_slice(&[2, 2, 0, 0, 1, 0, 32, 0, 64, 0, 0, 0, 22, 0, 0, 0]);
        expected.extend_from_slice(&[40, 0, 0, 0, 2, 0, 0, 0, 4, 0, 0, 0, 1, 0, 32, 0]);
        expected.extend_from_slice(&[0, 0, 0, 0, 24, 0, 0, 0]);
        expected.extend_from_slice(&[0; 16]);
        // XOR, bottom row first, BGRA.
        expected.extend_from_slice(&[255, 0, 0, 128, 255, 255, 255, 128]);
        expected.extend_from_slice(&[0, 0, 255, 255, 0, 255, 0, 0]);
        // AND mask, bottom row first, each padded to 4 bytes.
        expected.extend_from_slice(&[0, 0, 0, 0, 0b0100_0000, 0, 0, 0]);
        assert_eq!(encode(2, 2, data).unwrap(), expected);
    }

    #[test]
    fn round_trips_through_our_decoder() {
        for (width, height) in [(1, 1), (33, 7), (256, 256)] {
            let source = gradient(width, height);
            let ico = encode(width, height, source.clone()).unwrap();
            let object = IcoDecoder
                .decode(&ico, &DecodeContext::new(&Limits::default()))
                .unwrap();
            let buffer = &object.as_image().unwrap().buffer;
            assert_eq!((buffer.width, buffer.height), (width, height));
            assert_eq!(buffer.data, source, "{width}x{height}");
        }
    }

    #[test]
    fn fully_transparent_image_round_trips_through_the_mask() {
        let source = vec![7, 8, 9, 0, 1, 2, 3, 0];
        let ico = encode(2, 1, source.clone()).unwrap();
        let object = IcoDecoder
            .decode(&ico, &DecodeContext::new(&Limits::default()))
            .unwrap();
        assert_eq!(object.as_image().unwrap().buffer.data, source);
    }

    #[test]
    fn stores_256_as_0_and_rejects_257() {
        let ico = encode(256, 3, gradient(256, 3)).unwrap();
        assert_eq!(&ico[6..8], &[0, 3]);
        assert_eq!(&ico[22 + 4..22 + 12], &[0, 1, 0, 0, 6, 0, 0, 0]);
        for (width, height) in [(257, 1), (1, 257)] {
            assert!(matches!(
                encode(width, height, gradient(width, height)),
                Err(Error::UnsupportedFeature("ico: larger than 256x256"))
            ));
        }
    }

    #[test]
    fn accepts_every_pixel_format() {
        let gray = ImageBuffer::new(2, 1, PixelFormat::GrayAlpha8, vec![10, 0, 20, 255]).unwrap();
        let ico = encode_buffer(gray).unwrap();
        assert_eq!(&ico[62..70], &[10, 10, 10, 0, 20, 20, 20, 255]);
        assert_eq!(ico[70], 0b1000_0000);
        for format in [PixelFormat::Rgb8, PixelFormat::Gray8] {
            let len = format.bytes_per_pixel();
            let buffer = ImageBuffer::new(1, 1, format, vec![5; len]).unwrap();
            assert_eq!(&encode_buffer(buffer).unwrap()[62..66], &[5, 5, 5, 255]);
        }
    }

    #[test]
    fn rejects_zero_dimensions_and_bad_buffers() {
        let zero = ImageBuffer {
            width: 0,
            height: 4,
            format: PixelFormat::Rgba8,
            data: Vec::new(),
        };
        assert!(matches!(
            encode_buffer(zero),
            Err(Error::Corrupt("dimensions: zero"))
        ));
        let short = ImageBuffer {
            width: 2,
            height: 2,
            format: PixelFormat::Rgba8,
            data: vec![0; 15],
        };
        assert!(matches!(
            encode_buffer(short),
            Err(Error::Corrupt("image buffer: size mismatch"))
        ));
    }
}
