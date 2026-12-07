//! Single-shape GIF89a writer.

use midas_core::{EncodeOptions, Encoder, Error, ImageBuffer, Object, PixelFormat, Result};

use crate::{lzw, palette};

#[derive(Debug, Default, Clone, Copy)]
pub struct GifEncoder;

impl Encoder for GifEncoder {
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let image = obj.as_image().ok_or(Error::UnsupportedFormat)?;
        encode_image(
            image.buffer.width,
            image.buffer.height,
            image.buffer.format,
            &image.buffer.data,
        )
    }
}

/// Writes one deterministic GIF89a global-table frame.
///
/// `Corrupt("dimensions: zero")` for a zero axis;
/// `LimitExceeded("gif: dimension")` above `u16::MAX`;
/// `Corrupt("gif: pixel data size mismatch")` when `data.len()` does not match
/// the format's expected size.
pub(crate) fn encode_image(
    width: u32,
    height: u32,
    format: PixelFormat,
    data: &[u8],
) -> Result<Vec<u8>> {
    if width == 0 || height == 0 {
        return Err(Error::Corrupt("dimensions: zero"));
    }
    if width > u32::from(u16::MAX) || height > u32::from(u16::MAX) {
        return Err(Error::LimitExceeded("gif: dimension"));
    }
    let expected = ImageBuffer::expected_len(width, height, format)
        .ok_or(Error::Corrupt("gif: pixel data size mismatch"))?;
    if data.len() != expected {
        return Err(Error::Corrupt("gif: pixel data size mismatch"));
    }

    let rgba = normalise(format, data);
    let indexed = palette::index_pixels(&rgba);
    debug_assert_eq!(
        indexed.table.entries.len(),
        usize::from(indexed.table.table_len)
    );
    let min_code_size = (indexed.table.size_field + 1).max(2);

    let mut out = Vec::new();
    out.extend_from_slice(b"GIF89a");
    out.extend_from_slice(&(width as u16).to_le_bytes());
    out.extend_from_slice(&(height as u16).to_le_bytes());
    out.push(0x80 | 0x70 | indexed.table.size_field);
    out.push(0);
    out.push(0);
    for entry in &indexed.table.entries {
        out.extend_from_slice(entry);
    }

    out.extend_from_slice(&[0x21, 0xF9, 0x04]);
    out.push(if indexed.has_transparency { 0x01 } else { 0x00 });
    out.extend_from_slice(&[0x00, 0x00, indexed.transparent_index, 0x00]);

    out.push(0x2C);
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&(width as u16).to_le_bytes());
    out.extend_from_slice(&(height as u16).to_le_bytes());
    out.push(0x00);

    out.push(min_code_size);
    let payload = lzw::encode(min_code_size, &indexed.indices);
    for chunk in payload.chunks(255) {
        out.push(chunk.len() as u8);
        out.extend_from_slice(chunk);
    }
    out.push(0x00);
    out.push(0x3B);

    Ok(out)
}

fn normalise(format: PixelFormat, data: &[u8]) -> Vec<u8> {
    match format {
        PixelFormat::Rgba8 => data.to_vec(),
        PixelFormat::Rgb8 => data
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect(),
        PixelFormat::Gray8 => data
            .iter()
            .flat_map(|&value| [value, value, value, 255])
            .collect(),
        PixelFormat::GrayAlpha8 => data
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::GifDecoder;
    use midas_core::{Decoder, Image, Limits};

    fn encode(width: u32, height: u32, format: PixelFormat, data: Vec<u8>) -> Vec<u8> {
        encode_image(width, height, format, &data).expect("encode")
    }

    fn decode_gif(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let object = GifDecoder
            .decode(bytes, &Limits::default())
            .expect("decode");
        let image = object.as_image().expect("image object");
        (
            image.buffer.width,
            image.buffer.height,
            image.buffer.data.clone(),
        )
    }

    #[test]
    fn writes_gif89a_container_bytes() {
        let gif = encode(1, 1, PixelFormat::Rgba8, vec![255, 0, 0, 255]);
        assert_eq!(&gif[..6], b"GIF89a");
        assert_eq!(u16::from_le_bytes([gif[6], gif[7]]), 1); // width
        assert_eq!(u16::from_le_bytes([gif[8], gif[9]]), 1); // height
        assert_eq!(gif[10], 0xF0); // GCT, 8-bit resolution, 2 entries
        assert_eq!(gif[11], 0); // background index
        assert_eq!(gif[12], 0); // aspect
        assert_eq!(&gif[13..19], &[255, 0, 0, 0, 0, 0]); // colour, then the pad entry
    }

    #[test]
    fn always_writes_one_graphic_control_extension() {
        let gif = encode(1, 1, PixelFormat::Rgba8, vec![0, 0, 255, 255]);
        assert_eq!(&gif[19..21], &[0x21, 0xF9]);
        assert_eq!(gif[21], 4);
        assert_eq!(gif[22], 0); // no transparency
        assert_eq!(&gif[23..25], &[0, 0]); // delay
        assert_eq!(gif[25], 0); // transparent index
        assert_eq!(gif[26], 0); // block terminator
    }

    #[test]
    fn sets_the_transparent_flag_and_index() {
        let gif = encode(1, 1, PixelFormat::Rgba8, vec![1, 2, 3, 0]);
        assert_eq!(gif[22], 0x01);
        assert_eq!(gif[25], 0);
        // index 0 is the transparent slot; the LZW stream follows the descriptor.
        assert_eq!(gif[27], 0x2C);
    }

    #[test]
    fn writes_one_image_descriptor_at_the_origin() {
        let gif = encode(2, 3, PixelFormat::Rgba8, vec![0; 24]);
        let table_bytes = (2usize << (gif[10] & 0x07)) * 3;
        let descriptor = 6 + 7 + table_bytes + 8;
        assert_eq!(
            &gif[descriptor..descriptor + 10],
            &[0x2C, 0, 0, 0, 0, 2, 0, 3, 0, 0]
        );
        assert_eq!(*gif.last().unwrap(), 0x3B);
    }

    #[test]
    fn rounds_the_table_up_to_a_power_of_two() {
        let gif = encode(
            3,
            1,
            PixelFormat::Rgba8,
            vec![1, 0, 0, 255, 2, 0, 0, 255, 3, 0, 0, 255],
        );
        assert_eq!(gif[10], 0xF1); // 4 entries, size field 1
        assert_eq!(gif[13..25].as_chunks::<3>().0.len(), 4);
    }

    #[test]
    fn splits_lzw_data_into_sub_blocks() {
        let (width, height) = (64u32, 64u32);
        let mut rgba = Vec::new();
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&[(x * 4) as u8, (y * 4) as u8, 0, 255]);
            }
        }
        let gif = encode(width, height, PixelFormat::Rgba8, rgba);
        let table_bytes = (2usize << (gif[10] & 0x07)) * 3;
        let mut pos = 6 + 7 + table_bytes + 8 + 10 + 1; // past the LZW minimum code size
        let mut blocks = 0;
        while gif[pos] != 0 {
            let len = gif[pos] as usize;
            assert!(len <= 255);
            blocks += 1;
            pos += 1 + len;
        }
        assert!(blocks > 1, "a 64x64 frame does not fit one sub-block");
        assert_eq!(
            pos + 1,
            gif.len() - 1,
            "the terminator is immediately before the trailer"
        );
    }

    #[test]
    fn exact_palette_round_trips_through_the_decoder() {
        let rgba = vec![
            10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 10, 20, 30, 255,
        ];
        let gif = encode(2, 2, PixelFormat::Rgba8, rgba.clone());
        let (width, height, decoded) = decode_gif(&gif);
        assert_eq!((width, height), (2, 2));
        assert_eq!(decoded, rgba);
    }

    #[test]
    fn transparent_pixels_come_back_at_alpha_zero() {
        let rgba = vec![1, 2, 3, 0, 4, 5, 6, 255];
        let gif = encode(2, 1, PixelFormat::Rgba8, rgba);
        let (_, _, decoded) = decode_gif(&gif);
        assert_eq!(decoded, vec![0, 0, 0, 0, 4, 5, 6, 255]);
    }

    #[test]
    fn normalises_every_pixel_format() {
        let rgb = encode(1, 1, PixelFormat::Rgb8, vec![1, 2, 3]);
        assert_eq!(decode_gif(&rgb).2, vec![1, 2, 3, 255]);

        let gray = encode(1, 1, PixelFormat::Gray8, vec![7]);
        assert_eq!(decode_gif(&gray).2, vec![7, 7, 7, 255]);

        let gray_alpha = encode(1, 1, PixelFormat::GrayAlpha8, vec![7, 255]);
        assert_eq!(decode_gif(&gray_alpha).2, vec![7, 7, 7, 255]);
    }

    #[test]
    fn is_deterministic() {
        let rgba: Vec<u8> = (0..64u32)
            .flat_map(|i| [(i * 3) as u8, (i * 5) as u8, (i * 7) as u8, 255])
            .collect();
        assert_eq!(
            encode(8, 8, PixelFormat::Rgba8, rgba.clone()),
            encode(8, 8, PixelFormat::Rgba8, rgba)
        );
    }

    #[test]
    fn accepts_an_image_object() {
        // `Object` has only the `Image` variant today, so the `UnsupportedFormat`
        // arm is unreachable from a public caller; it stays in `encode` for parity
        // with the other encoders, and this test pins the happy path through it.
        let buffer = ImageBuffer::rgba8(1, 1, vec![0; 4]).unwrap();
        let object = Object::Image(Image::new(buffer));
        assert!(GifEncoder
            .encode(&object, &EncodeOptions::default())
            .is_ok());
    }

    #[test]
    fn rejects_zero_dimensions() {
        assert!(matches!(
            encode_image(0, 1, PixelFormat::Rgba8, &[]),
            Err(Error::Corrupt("dimensions: zero"))
        ));
        assert!(matches!(
            encode_image(1, 0, PixelFormat::Rgba8, &[]),
            Err(Error::Corrupt("dimensions: zero"))
        ));
    }

    #[test]
    fn rejects_dimension_above_u16_max() {
        assert!(matches!(
            encode_image(65_536, 1, PixelFormat::Rgba8, &[]),
            Err(Error::LimitExceeded("gif: dimension"))
        ));
        assert!(matches!(
            encode_image(1, 65_536, PixelFormat::Rgba8, &[]),
            Err(Error::LimitExceeded("gif: dimension"))
        ));
    }

    #[test]
    fn rejects_pixel_data_size_mismatch() {
        assert!(matches!(
            encode_image(2, 2, PixelFormat::Rgba8, &[0; 15]),
            Err(Error::Corrupt("gif: pixel data size mismatch"))
        ));
        assert!(matches!(
            encode_image(1, 1, PixelFormat::Rgb8, &[0; 2]),
            Err(Error::Corrupt("gif: pixel data size mismatch"))
        ));
    }
}
