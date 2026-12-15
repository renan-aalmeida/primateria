//! Encoder: uncompressed, top-left origin, with a TGA 2.0 footer.

use midas_core::{EncodeOptions, Encoder, Error, Object, PixelFormat, Result};

use crate::header::{HEADER_LEN, SIGNATURE};

/// Descriptor bit 5: rows run top to bottom.
const TOP_LEFT: u8 = 0x20;

/// Writes `Gray8` as type 3, 8-bit; every other format as type 2, 24-bit BGR
/// when every alpha is 255, else 32-bit BGRA with 8 alpha bits. Output is
/// deterministic and ends with a footer that has no extension or developer
/// area, so it probes as `Certain`.
#[derive(Debug, Default, Clone, Copy)]
pub struct TgaEncoder;

impl Encoder for TgaEncoder {
    /// `UnsupportedFormat` for a non-image `Object`; `Corrupt("dimensions:
    /// zero")`; `LimitExceeded("tga: dimension")` above 65535;
    /// `Corrupt("image buffer: size mismatch")` from `to_format`.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let buffer = &obj.as_image().ok_or(Error::UnsupportedFormat)?.buffer;
        if buffer.width == 0 || buffer.height == 0 {
            return Err(Error::Corrupt("dimensions: zero"));
        }
        let too_big = |_| Error::LimitExceeded("tga: dimension");
        let width = u16::try_from(buffer.width).map_err(too_big)?;
        let height = u16::try_from(buffer.height).map_err(too_big)?;

        let (image_type, depth, pixels) = if buffer.format == PixelFormat::Gray8 {
            (3, 8, buffer.to_format(PixelFormat::Gray8)?.data.clone())
        } else {
            let rgba = buffer.to_format(PixelFormat::Rgba8)?;
            let pixels = rgba.data.as_chunks::<4>().0.iter();
            if pixels.clone().all(|&[_, _, _, a]| a == 255) {
                (2, 24, pixels.flat_map(|&[r, g, b, _]| [b, g, r]).collect())
            } else {
                (
                    2,
                    32,
                    pixels.flat_map(|&[r, g, b, a]| [b, g, r, a]).collect(),
                )
            }
        };
        let alpha_bits = if depth == 32 { 8 } else { 0 };

        let mut out = Vec::with_capacity(HEADER_LEN + pixels.len() + 8 + SIGNATURE.len());
        out.extend_from_slice(&[0, 0, image_type, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.extend_from_slice(&[depth, TOP_LEFT | alpha_bits]);
        out.extend_from_slice(&pixels);
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(SIGNATURE);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TgaDecoder, TgaProbe};
    use midas_core::{Confidence, DecodeContext, Decoder, Image, ImageBuffer, Limits, Probe};

    fn encode(format: PixelFormat, width: u32, height: u32, data: Vec<u8>) -> Vec<u8> {
        let buffer = ImageBuffer::new(width, height, format, data).unwrap();
        TgaEncoder
            .encode(
                &Object::Image(Image::new(buffer)),
                &EncodeOptions::default(),
            )
            .expect("encode")
    }

    fn footer() -> Vec<u8> {
        let mut footer = vec![0; 8];
        footer.extend_from_slice(SIGNATURE);
        footer
    }

    fn file(header: [u8; 18], pixels: &[u8]) -> Vec<u8> {
        [&header[..], pixels, &footer()].concat()
    }

    #[test]
    fn translucent_rgba_is_32_bit_bgra() {
        let tga = encode(PixelFormat::Rgba8, 2, 1, vec![1, 2, 3, 4, 5, 6, 7, 255]);
        let header = [0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 1, 0, 32, 0x28];
        assert_eq!(tga, file(header, &[3, 2, 1, 4, 7, 6, 5, 255]));
    }

    #[test]
    fn opaque_colour_is_24_bit_bgr() {
        let header = [0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 2, 0, 24, 0x20];
        let expected = file(header, &[3, 2, 1, 6, 5, 4]);
        let rgb = encode(PixelFormat::Rgb8, 1, 2, vec![1, 2, 3, 4, 5, 6]);
        assert_eq!(rgb, expected);
        let rgba = encode(PixelFormat::Rgba8, 1, 2, vec![1, 2, 3, 255, 4, 5, 6, 255]);
        assert_eq!(rgba, expected);
    }

    #[test]
    fn gray_is_8_bit_type_3() {
        let tga = encode(PixelFormat::Gray8, 3, 1, vec![0, 128, 255]);
        let header = [0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 1, 0, 8, 0x20];
        assert_eq!(tga, file(header, &[0, 128, 255]));
    }

    #[test]
    fn gray_alpha_follows_the_colour_rule() {
        let translucent = encode(PixelFormat::GrayAlpha8, 1, 1, vec![9, 100]);
        let header = [0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 32, 0x28];
        assert_eq!(translucent, file(header, &[9, 9, 9, 100]));
        let opaque = encode(PixelFormat::GrayAlpha8, 1, 1, vec![9, 255]);
        let header = [0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 24, 0x20];
        assert_eq!(opaque, file(header, &[9, 9, 9]));
    }

    #[test]
    fn output_probes_certain_and_round_trips() {
        for (format, data) in [
            (PixelFormat::Rgba8, (0..24).collect::<Vec<u8>>()),
            (PixelFormat::Rgb8, (0..18).collect()),
            (PixelFormat::Gray8, (0..6).collect()),
            (PixelFormat::GrayAlpha8, (0..12).collect()),
        ] {
            let tga = encode(format, 3, 2, data.clone());
            assert_eq!(TgaProbe.probe(&tga), Confidence::Certain, "{format:?}");
            let decoded = TgaDecoder
                .decode(&tga, &DecodeContext::new(&Limits::default()))
                .expect("decode");
            let source = ImageBuffer::new(3, 2, format, data).unwrap();
            let expected = source.to_format(PixelFormat::Rgba8).unwrap();
            let image = decoded.as_image().unwrap();
            assert_eq!(
                image.buffer.to_format(PixelFormat::Rgba8).unwrap().data,
                expected.data,
                "{format:?}"
            );
        }
    }

    #[test]
    fn is_deterministic() {
        let first = encode(PixelFormat::Rgba8, 4, 4, (0..64).collect());
        let second = encode(PixelFormat::Rgba8, 4, 4, (0..64).collect());
        assert_eq!(first, second);
    }

    fn encode_raw(width: u32, height: u32, data: Vec<u8>) -> Result<Vec<u8>> {
        let buffer = ImageBuffer {
            width,
            height,
            format: PixelFormat::Gray8,
            data,
        };
        TgaEncoder.encode(
            &Object::Image(Image::new(buffer)),
            &EncodeOptions::default(),
        )
    }

    #[test]
    fn rejects_dimensions_tga_cannot_store() {
        assert!(matches!(
            encode_raw(0, 0, vec![]),
            Err(Error::Corrupt("dimensions: zero"))
        ));
        assert!(matches!(
            encode_raw(65536, 1, vec![0; 65536]),
            Err(Error::LimitExceeded("tga: dimension"))
        ));
        assert!(matches!(
            encode_raw(1, 65536, vec![0; 65536]),
            Err(Error::LimitExceeded("tga: dimension"))
        ));
        assert!(encode_raw(65535, 1, vec![0; 65535]).is_ok());
    }

    #[test]
    fn rejects_a_size_mismatch() {
        assert!(matches!(
            encode_raw(2, 2, vec![0; 3]),
            Err(Error::Corrupt("image buffer: size mismatch"))
        ));
    }
}
