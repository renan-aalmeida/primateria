//! Encoder: P5 or P6 when the image is opaque, else P7; always maxval 255.

use midas_core::{EncodeOptions, Encoder, Error, Object, PixelFormat, Result};

#[derive(Debug, Default, Clone, Copy)]
pub struct PnmEncoder;

impl Encoder for PnmEncoder {
    /// Grey (`Gray8`, `GrayAlpha8`) becomes P5 and colour becomes P6 when every
    /// alpha value is 255; otherwise P7 with `TUPLTYPE GRAYSCALE_ALPHA` or
    /// `RGB_ALPHA`. The header is minimal and deterministic.
    ///
    /// `UnsupportedFormat` for a non-image `Object`;
    /// `Corrupt("dimensions: zero")` for a zero axis;
    /// `Corrupt("image buffer: size mismatch")` from `to_format`.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let image = obj.as_image().ok_or(Error::UnsupportedFormat)?;
        let buffer = &image.buffer;
        let (width, height) = (buffer.width, buffer.height);
        if width == 0 || height == 0 {
            return Err(Error::Corrupt("dimensions: zero"));
        }
        let channels = buffer.format.bytes_per_pixel();
        let has_alpha = matches!(buffer.format, PixelFormat::GrayAlpha8 | PixelFormat::Rgba8);
        let opaque = !has_alpha
            || buffer
                .data
                .iter()
                .skip(channels - 1)
                .step_by(channels)
                .all(|&alpha| alpha == 255);
        let gray = matches!(buffer.format, PixelFormat::Gray8 | PixelFormat::GrayAlpha8);
        let (format, header) = match (gray, opaque) {
            (true, true) => (PixelFormat::Gray8, format!("P5\n{width} {height}\n255\n")),
            (false, true) => (PixelFormat::Rgb8, format!("P6\n{width} {height}\n255\n")),
            (true, false) => (
                PixelFormat::GrayAlpha8,
                pam(width, height, 2, "GRAYSCALE_ALPHA"),
            ),
            (false, false) => (PixelFormat::Rgba8, pam(width, height, 4, "RGB_ALPHA")),
        };
        let pixels = buffer.to_format(format)?;
        let mut out = header.into_bytes();
        out.extend_from_slice(&pixels.data);
        Ok(out)
    }
}

fn pam(width: u32, height: u32, depth: u8, tupltype: &str) -> String {
    format!(
        "P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH {depth}\nMAXVAL 255\nTUPLTYPE {tupltype}\nENDHDR\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::PnmDecoder;
    use midas_core::{DecodeContext, Decoder, Image, ImageBuffer, Limits};

    fn encode(format: PixelFormat, width: u32, data: &[u8]) -> Vec<u8> {
        let height = (data.len() / format.bytes_per_pixel()) as u32 / width;
        let buffer = ImageBuffer::new(width, height, format, data.to_vec()).unwrap();
        PnmEncoder
            .encode(
                &Object::Image(Image::new(buffer)),
                &EncodeOptions::default(),
            )
            .expect("encode")
    }

    #[test]
    fn opaque_colour_is_p6() {
        let rgba = encode(PixelFormat::Rgba8, 2, &[1, 2, 3, 255, 4, 5, 6, 255]);
        assert_eq!(rgba, b"P6\n2 1\n255\n\x01\x02\x03\x04\x05\x06");
        let rgb = encode(PixelFormat::Rgb8, 1, &[1, 2, 3, 4, 5, 6]);
        assert_eq!(rgb, b"P6\n1 2\n255\n\x01\x02\x03\x04\x05\x06");
    }

    #[test]
    fn opaque_grey_is_p5() {
        let gray = encode(PixelFormat::Gray8, 3, &[0, 128, 255]);
        assert_eq!(gray, b"P5\n3 1\n255\n\x00\x80\xFF");
        let gray_alpha = encode(PixelFormat::GrayAlpha8, 2, &[7, 255, 9, 255]);
        assert_eq!(gray_alpha, b"P5\n2 1\n255\n\x07\x09");
    }

    #[test]
    fn translucent_colour_is_p7_rgb_alpha() {
        let rgba = encode(PixelFormat::Rgba8, 2, &[1, 2, 3, 255, 4, 5, 6, 254]);
        assert_eq!(
            rgba,
            b"P7\nWIDTH 2\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n\
              \x01\x02\x03\xFF\x04\x05\x06\xFE"
        );
    }

    #[test]
    fn translucent_grey_is_p7_grayscale_alpha() {
        let gray_alpha = encode(PixelFormat::GrayAlpha8, 1, &[7, 255, 9, 0]);
        assert_eq!(
            gray_alpha,
            b"P7\nWIDTH 1\nHEIGHT 2\nDEPTH 2\nMAXVAL 255\nTUPLTYPE GRAYSCALE_ALPHA\nENDHDR\n\
              \x07\xFF\x09\x00"
        );
    }

    #[test]
    fn rejects_zero_dimensions_and_bad_buffers() {
        let encode_raw = |width, height, data: Vec<u8>| {
            let buffer = ImageBuffer {
                width,
                height,
                format: PixelFormat::Rgb8,
                data,
            };
            PnmEncoder.encode(
                &Object::Image(Image::new(buffer)),
                &EncodeOptions::default(),
            )
        };
        assert!(matches!(
            encode_raw(0, 1, vec![]),
            Err(Error::Corrupt("dimensions: zero"))
        ));
        assert!(matches!(
            encode_raw(1, 1, vec![0; 2]),
            Err(Error::Corrupt("image buffer: size mismatch"))
        ));
    }

    #[test]
    fn round_trips_every_format_through_the_decoder() {
        for (format, data) in [
            (PixelFormat::Gray8, vec![0, 1, 254, 255]),
            (
                PixelFormat::GrayAlpha8,
                vec![0, 0, 1, 1, 254, 254, 255, 255],
            ),
            (PixelFormat::Rgb8, (0..12).collect()),
            (
                PixelFormat::Rgba8,
                (0..16).map(|value| value * 17).collect(),
            ),
        ] {
            let encoded = encode(format, 2, &data);
            let decoded = PnmDecoder
                .decode(&encoded, &DecodeContext::new(&Limits::default()))
                .expect("decode our pnm");
            let image = decoded.as_image().unwrap();
            assert_eq!(image.buffer.format, format);
            assert_eq!(image.buffer.data, data, "{format:?}");
        }
    }
}
