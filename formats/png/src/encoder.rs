use midas_core::{EncodeOptions, Encoder, Error, ImageBuffer, Object, PixelFormat, Result};

use crate::chunk::write_chunk;

/// The 8-byte PNG signature.
pub const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// `miniz_oxide` compression level passed to `compress_to_vec_zlib`.
pub const ZLIB_COMPRESSION_LEVEL: u8 = 6;

#[derive(Debug, Default, Clone, Copy)]
pub struct PngEncoder;

impl Encoder for PngEncoder {
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let image = obj.as_image().ok_or(Error::UnsupportedFormat)?;
        let buffer = image.buffer.to_format(PixelFormat::Rgba8)?;
        encode_rgba8(buffer.width, buffer.height, &buffer.data)
    }
}

/// `Corrupt("png: pixel data size mismatch")` if `data.len() != width * height * 4`.
pub(crate) fn encode_rgba8(width: u32, height: u32, data: &[u8]) -> Result<Vec<u8>> {
    let expected = ImageBuffer::expected_len(width, height, PixelFormat::Rgba8)
        .ok_or(Error::Corrupt("png: pixel data size mismatch"))?;
    if data.len() != expected {
        return Err(Error::Corrupt("png: pixel data size mismatch"));
    }

    let filtered = filter_none_stream(width, height, data);
    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&filtered, ZLIB_COMPRESSION_LEVEL);

    let mut ihdr = [0u8; 13];
    ihdr[..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // colour type: truecolour with alpha
                 // bytes 10..13 stay 0: compression, filter method, interlace

    let mut out = Vec::new();
    out.extend_from_slice(&PNG_SIGNATURE);
    write_chunk(&mut out, *b"IHDR", &ihdr)?;
    write_chunk(&mut out, *b"IDAT", &compressed)?;
    write_chunk(&mut out, *b"IEND", &[])?;
    Ok(out)
}

/// Filter byte 0x00 + one row of `width * 4` bytes, repeated `height` times.
pub(crate) fn filter_none_stream(width: u32, height: u32, data: &[u8]) -> Vec<u8> {
    let row_len = width as usize * 4;
    let mut out = Vec::with_capacity((row_len + 1) * height as usize);
    for row in 0..height as usize {
        out.push(0x00);
        let start = row * row_len;
        let row_bytes = data
            .get(start..start.saturating_add(row_len))
            .unwrap_or_default();
        out.extend_from_slice(row_bytes);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use midas_core::{Image, ImageBuffer};

    fn encode(width: u32, height: u32, data: Vec<u8>) -> Vec<u8> {
        let buffer = ImageBuffer::rgba8(width, height, data).unwrap();
        let obj = Object::Image(Image::new(buffer));
        PngEncoder.encode(&obj, &EncodeOptions::default()).unwrap()
    }

    fn chunk_payload<'a>(png: &'a [u8], fourcc: &[u8; 4]) -> &'a [u8] {
        let mut pos = 8;
        while pos + 8 <= png.len() {
            let len =
                u32::from_be_bytes([png[pos], png[pos + 1], png[pos + 2], png[pos + 3]]) as usize;
            let kind = &png[pos + 4..pos + 8];
            let start = pos + 8;
            let end = start + len;
            if kind == fourcc {
                return &png[start..end];
            }
            pos = end + 4;
        }
        panic!("chunk not found");
    }

    #[test]
    fn signature_is_png_signature() {
        let png = encode(1, 1, vec![1, 2, 3, 4]);
        assert_eq!(&png[..8], &PNG_SIGNATURE);
    }

    #[test]
    fn ihdr_fields_are_rgba8_non_interlaced() {
        let png = encode(3, 2, vec![0; 3 * 2 * 4]);
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes([png[8], png[9], png[10], png[11]]), 13);
        assert_eq!(u32::from_be_bytes([png[16], png[17], png[18], png[19]]), 3);
        assert_eq!(u32::from_be_bytes([png[20], png[21], png[22], png[23]]), 2);
        assert_eq!(png[24], 8, "bit depth");
        assert_eq!(png[25], 6, "colour type: truecolour with alpha");
        assert_eq!(png[26], 0, "compression");
        assert_eq!(png[27], 0, "filter");
        assert_eq!(png[28], 0, "interlace");
    }

    #[test]
    fn one_by_one_rgba_matches_golden_header() {
        let png = encode(1, 1, vec![255, 0, 0, 255]);
        // IHDR payload: 00 00 00 01 00 00 00 01 08 06 00 00 00 → CRC 0x1f15c489.
        assert_eq!(&png[29..33], &[0x1F, 0x15, 0xC4, 0x89]);
        // The IDAT length field follows the IHDR CRC; its fourcc is 4 bytes later.
        assert_eq!(&png[37..41], b"IDAT");
    }

    #[test]
    fn single_idat_and_iend_terminate() {
        let png = encode(2, 2, vec![0; 16]);
        let count = |needle: &[u8]| {
            png.windows(needle.len())
                .filter(|window| *window == needle)
                .count()
        };
        assert_eq!(count(b"IDAT"), 1);
        assert_eq!(count(b"IEND"), 1);
        assert_eq!(&png[png.len() - 12..png.len() - 8], &[0, 0, 0, 0]);
        assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
        assert_eq!(&png[png.len() - 4..], &0xAE42_6082u32.to_be_bytes());
    }

    #[test]
    fn idat_decompresses_to_filter_zero_rows() {
        let (width, height) = (3u32, 2u32);
        let data: Vec<u8> = (0..width * height * 4).map(|i| i as u8).collect();
        let png = encode(width, height, data.clone());
        let idat = chunk_payload(&png, b"IDAT");
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(idat).unwrap();
        let expected = filter_none_stream(width, height, &data);
        assert_eq!(raw, expected);
        let row_len = width as usize * 4;
        for row in 0..height as usize {
            assert_eq!(raw[row * (row_len + 1)], 0x00);
            assert_eq!(
                &raw[row * (row_len + 1) + 1..(row + 1) * (row_len + 1)],
                &data[row * row_len..(row + 1) * row_len]
            );
        }
    }

    #[test]
    fn encode_is_deterministic() {
        let first = encode(4, 4, (0..64).collect());
        let second = encode(4, 4, (0..64).collect());
        assert_eq!(first, second);
    }

    #[test]
    fn rejects_rgb8_buffer_with_an_extra_byte() {
        let buffer = ImageBuffer {
            width: 1,
            height: 1,
            format: PixelFormat::Rgb8,
            data: vec![1, 2, 3, 4],
        };
        let obj = Object::Image(Image::new(buffer));
        let err = PngEncoder
            .encode(&obj, &EncodeOptions::default())
            .unwrap_err();
        assert!(matches!(err, Error::Corrupt("image buffer: size mismatch")));
    }

    #[test]
    fn rgb8_is_written_as_opaque_rgba8() {
        let buffer = ImageBuffer::new(1, 1, PixelFormat::Rgb8, vec![1, 2, 3]).unwrap();
        let obj = Object::Image(Image::new(buffer));
        let png = PngEncoder.encode(&obj, &EncodeOptions::default()).unwrap();
        assert_eq!(png, encode(1, 1, vec![1, 2, 3, 255]));
    }

    #[test]
    fn filter_none_stream_prepends_zero_per_row() {
        let data: Vec<u8> = (0..16).collect();
        let out = filter_none_stream(2, 2, &data);
        assert_eq!(out.len(), 2 * (1 + 8));
        assert_eq!(out[0], 0);
        assert_eq!(out[9], 0);
    }
}
