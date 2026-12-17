//! BMP decoder: orchestration, uncompressed unpacking and row order.

use primateria_core::{
    DecodeContext, Decoder, Error, FormatId, Image, ImageBuffer, Object, PixelFormat, Result,
};

use crate::header::{parse_file_header, parse_info_header, InfoHeader, RawMasks};
use crate::masks::{self, Masks};
use crate::palette::{read_palette, Palette};
use crate::rle::decode_rle;

/// Decodes BMP files into `Rgba8`, honouring `Limits` before allocating.
///
/// Returns the exact errors of design §6.5, plus core's
/// `Corrupt("dimensions: zero")`, `LimitExceeded("dimension")` and
/// `LimitExceeded("pixels")`.
#[derive(Debug, Default, Clone, Copy)]
pub struct BmpDecoder;

impl Decoder for BmpDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let file = parse_file_header(input)?;
        let info = parse_info_header(input)?;
        debug_assert!(info.header_end <= info.palette_offset);
        let pixels_offset = file.pixels_offset as usize;
        if pixels_offset < info.palette_offset || pixels_offset > input.len() {
            return Err(Error::Corrupt("bmp: invalid pixel offset"));
        }

        if matches!(info.compression, 4 | 5) {
            limits.check_dimensions(info.width, info.height)?;
            return decode_embedded(&input[pixels_offset..], &info, ctx);
        }

        let palette = if matches!(info.bit_count, 1 | 4 | 8) {
            Some(read_palette(
                input,
                info.palette_offset,
                info.kind.palette_entry_size(),
                info.bit_count,
                info.colors_used,
                pixels_offset,
            )?)
        } else {
            None
        };

        limits.check_dimensions(info.width, info.height)?;

        if matches!(info.compression, 1 | 2) {
            let palette = palette
                .as_ref()
                .ok_or(Error::Corrupt("bmp: invalid palette size"))?;
            let rgba = decode_rle(
                input,
                pixels_offset,
                info.width,
                info.height,
                info.bit_count,
                palette,
            )?;
            return rgba_object(&info, rgba);
        }

        let masks = resolve_masks(&info)?;
        let rgba = decode_uncompressed(input, pixels_offset, &info, palette.as_ref(), masks)?;
        rgba_object(&info, rgba)
    }
}

fn rgba_object(info: &InfoHeader, rgba: Vec<u8>) -> Result<Object<'static>> {
    let mut image = Image::new(ImageBuffer::rgba8(info.width, info.height, rgba)?);
    image.meta.dpi = info.dpi;
    Ok(Object::Image(image))
}

/// `BI_JPEG` (4) and `BI_PNG` (5) pixel data is a whole JPEG or PNG file,
/// decoded by the registered decoder for that format. Without one it is
/// `UnsupportedFeature("nested image")`; an image whose size differs from the
/// header's is `Corrupt("bmp: embedded image size mismatch")`.
fn decode_embedded<'a>(
    payload: &'a [u8],
    info: &InfoHeader,
    ctx: &DecodeContext<'_>,
) -> Result<Object<'a>> {
    let id = if info.compression == 4 {
        FormatId::Jpeg
    } else {
        FormatId::Png
    };
    let object = ctx.decode_nested(id, payload)?;
    let size = object
        .as_image()
        .map(|image| (image.buffer.width, image.buffer.height));
    if size != Some((info.width, info.height)) {
        return Err(Error::Corrupt("bmp: embedded image size mismatch"));
    }
    Ok(object)
}

/// `BI_BITFIELDS` uses the file's masks; `BI_RGB` 16/32 bpp use the built-in
/// 555/888 presets (so 32-bpp stays opaque); everything else has no masks.
fn resolve_masks(info: &InfoHeader) -> Result<Option<Masks>> {
    if info.compression == 3 {
        let raw = info.masks.unwrap_or(RawMasks {
            red: 0,
            green: 0,
            blue: 0,
            alpha: 0,
        });
        return Ok(Some(masks::from_masks(
            raw.red,
            raw.green,
            raw.blue,
            raw.alpha,
            u32::from(info.bit_count),
        )?));
    }
    Ok(match info.bit_count {
        16 => Some(masks::rgb555()),
        32 => Some(masks::rgb888()),
        _ => None,
    })
}

/// `Corrupt("bmp: truncated pixel data")` when `pixels_offset + stride *
/// height` is past the input; `Corrupt("bmp: palette index out of range")` for
/// a bad palette index.
fn decode_uncompressed(
    input: &[u8],
    pixels_offset: usize,
    info: &InfoHeader,
    palette: Option<&Palette>,
    masks: Option<Masks>,
) -> Result<Vec<u8>> {
    let stride = row_stride(info.width, info.bit_count);
    let needed = stride
        .checked_mul(u64::from(info.height))
        .ok_or(Error::Corrupt("bmp: truncated pixel data"))?;
    let end = (pixels_offset as u64)
        .checked_add(needed)
        .ok_or(Error::Corrupt("bmp: truncated pixel data"))?;
    if end > input.len() as u64 {
        return Err(Error::Corrupt("bmp: truncated pixel data"));
    }

    let width = info.width as usize;
    let height = info.height as usize;
    let stride = stride as usize;
    let total = ImageBuffer::expected_len(info.width, info.height, PixelFormat::Rgba8)
        .ok_or(Error::Corrupt("bmp: truncated pixel data"))?;
    let mut out = vec![0u8; total];

    for row in 0..height {
        let row_start = pixels_offset + row * stride;
        let row_bytes = &input[row_start..row_start + stride];
        let dest_row = if info.top_down { row } else { height - 1 - row };
        if info.bit_count == 24 {
            // The common case, without `unpack_pixel`'s per-pixel dispatch.
            let dest = &mut out[dest_row * width * 4..][..width * 4];
            for (pixel, bgr) in dest
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(row_bytes.as_chunks::<3>().0)
            {
                *pixel = [bgr[2], bgr[1], bgr[0], 255];
            }
            continue;
        }
        for x in 0..width {
            let pixel = unpack_pixel(row_bytes, x, info.bit_count, palette, masks.as_ref())?;
            let offset = (dest_row * width + x) * 4;
            out[offset..offset + 4].copy_from_slice(&pixel);
        }
    }
    Ok(out)
}

fn unpack_pixel(
    row: &[u8],
    x: usize,
    bpp: u16,
    palette: Option<&Palette>,
    masks: Option<&Masks>,
) -> Result<[u8; 4]> {
    match bpp {
        1 => palette_pixel(palette, usize::from((row[x / 8] >> (7 - x % 8)) & 1)),
        4 => {
            let byte = row[x / 2];
            let index = if x.is_multiple_of(2) {
                byte >> 4
            } else {
                byte & 0x0F
            };
            palette_pixel(palette, usize::from(index))
        }
        8 => palette_pixel(palette, usize::from(row[x])),
        16 => {
            let start = x * 2;
            let word = u32::from(u16::from_le_bytes([row[start], row[start + 1]]));
            masked_pixel(masks, word)
        }
        24 => {
            let start = x * 3;
            Ok([row[start + 2], row[start + 1], row[start], 255])
        }
        32 => {
            let start = x * 4;
            let word =
                u32::from_le_bytes([row[start], row[start + 1], row[start + 2], row[start + 3]]);
            masked_pixel(masks, word)
        }
        _ => Err(Error::Corrupt("bmp: invalid bit depth")),
    }
}

fn palette_pixel(palette: Option<&Palette>, index: usize) -> Result<[u8; 4]> {
    let palette = palette.ok_or(Error::Corrupt("bmp: palette index out of range"))?;
    let [red, green, blue] = palette.get(index)?;
    Ok([red, green, blue, 255])
}

fn masked_pixel(masks: Option<&Masks>, word: u32) -> Result<[u8; 4]> {
    let masks = masks.ok_or(Error::Corrupt("bmp: invalid colour masks"))?;
    Ok([
        masks.red.extract(word),
        masks.green.extract(word),
        masks.blue.extract(word),
        masks.alpha.map_or(255, |alpha| alpha.extract(word)),
    ])
}

/// `((bpp * width + 31) / 32) * 4` in `u64`.
fn row_stride(width: u32, bpp: u16) -> u64 {
    (u64::from(bpp) * u64::from(width)).div_ceil(32) * 4
}

#[cfg(test)]
mod tests {
    use super::*;
    use primateria_core::{ColorSpace, DecodeContext, Decoder, Limits, PixelFormat};

    struct BmpBuilder {
        width: u32,
        height: u32,
        bpp: u16,
        compression: u32,
        header_len: usize,
        colors_used: u32,
        palette: Vec<[u8; 4]>,
        masks: Option<[u32; 4]>,
        pixels: Vec<u8>,
    }

    impl BmpBuilder {
        fn new(width: u32, height: u32, bpp: u16) -> Self {
            BmpBuilder {
                width,
                height,
                bpp,
                compression: 0,
                header_len: 40,
                colors_used: 0,
                palette: Vec::new(),
                masks: None,
                pixels: Vec::new(),
            }
        }

        fn header_len(mut self, len: usize) -> Self {
            self.header_len = len;
            self
        }

        fn compression(mut self, value: u32) -> Self {
            self.compression = value;
            self
        }

        fn colors_used(mut self, value: u32) -> Self {
            self.colors_used = value;
            self
        }

        fn palette(mut self, entries: &[[u8; 4]]) -> Self {
            self.palette = entries.to_vec();
            self
        }

        fn masks(mut self, red: u32, green: u32, blue: u32, alpha: u32) -> Self {
            self.masks = Some([red, green, blue, alpha]);
            self
        }

        fn pixels(mut self, bytes: &[u8]) -> Self {
            self.pixels = bytes.to_vec();
            self
        }

        fn build(self) -> Vec<u8> {
            let mut dib = vec![0u8; self.header_len];
            put_u32(&mut dib, 0, self.header_len as u32);
            if self.header_len == 12 {
                put_u16(&mut dib, 4, self.width as u16);
                put_u16(&mut dib, 6, self.height as u16);
                put_u16(&mut dib, 8, 1);
                put_u16(&mut dib, 10, self.bpp);
            } else {
                put_i32(&mut dib, 4, self.width as i32);
                put_i32(&mut dib, 8, self.height as i32);
                put_u16(&mut dib, 12, 1);
                put_u16(&mut dib, 14, self.bpp);
                put_u32(&mut dib, 16, self.compression);
                put_u32(&mut dib, 20, self.pixels.len() as u32);
                put_u32(&mut dib, 32, self.colors_used);
                if let Some([red, green, blue, alpha]) = self.masks {
                    if self.header_len >= 52 {
                        put_u32(&mut dib, 40, red);
                        put_u32(&mut dib, 44, green);
                        put_u32(&mut dib, 48, blue);
                        if self.header_len >= 56 {
                            put_u32(&mut dib, 52, alpha);
                        }
                    }
                }
            }

            let mut trailing = Vec::new();
            if self.header_len == 40 && self.compression == 3 {
                let [red, green, blue, _] = self.masks.unwrap_or([0; 4]);
                trailing.extend_from_slice(&red.to_le_bytes());
                trailing.extend_from_slice(&green.to_le_bytes());
                trailing.extend_from_slice(&blue.to_le_bytes());
            }

            let entry_size = if self.header_len == 12 { 3 } else { 4 };
            let mut palette_bytes = Vec::new();
            for entry in &self.palette {
                palette_bytes.push(entry[2]);
                palette_bytes.push(entry[1]);
                palette_bytes.push(entry[0]);
                if entry_size == 4 {
                    palette_bytes.push(entry[3]);
                }
            }

            let offset = 14 + self.header_len + trailing.len() + palette_bytes.len();
            let mut out = Vec::new();
            out.extend_from_slice(b"BM");
            out.extend_from_slice(&((offset + self.pixels.len()) as u32).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&(offset as u32).to_le_bytes());
            out.extend_from_slice(&dib);
            out.extend_from_slice(&trailing);
            out.extend_from_slice(&palette_bytes);
            out.extend_from_slice(&self.pixels);
            out
        }
    }

    fn put_u16(buffer: &mut [u8], offset: usize, value: u16) {
        buffer[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn put_u32(buffer: &mut [u8], offset: usize, value: u32) {
        buffer[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn put_i32(buffer: &mut [u8], offset: usize, value: i32) {
        buffer[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn decode(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let object = BmpDecoder
            .decode(bytes, &DecodeContext::new(&Limits::default()))
            .expect("decode");
        let image = object.as_image().expect("image object");
        (
            image.buffer.width,
            image.buffer.height,
            image.buffer.data.clone(),
        )
    }

    fn decode_error(bytes: &[u8]) -> Error {
        BmpDecoder
            .decode(bytes, &DecodeContext::new(&Limits::default()))
            .expect_err("must fail")
    }

    fn pixel(rgba: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
        let offset = (y * width + x) * 4;
        rgba[offset..offset + 4]
            .try_into()
            .expect("four channel pixel")
    }

    #[test]
    fn decodes_1bpp_palette() {
        let bytes = BmpBuilder::new(3, 2, 1)
            .palette(&[[255, 0, 0, 0], [0, 255, 0, 0]])
            .pixels(&[0b1010_0000, 0, 0, 0, 0b0100_0000, 0, 0, 0])
            .build();
        let (width, height, rgba) = decode(&bytes);
        assert_eq!((width, height), (3, 2));
        assert_eq!(pixel(&rgba, 3, 0, 1), [0, 255, 0, 255]);
        assert_eq!(pixel(&rgba, 3, 1, 1), [255, 0, 0, 255]);
        assert_eq!(pixel(&rgba, 3, 2, 1), [0, 255, 0, 255]);
        assert_eq!(pixel(&rgba, 3, 0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&rgba, 3, 1, 0), [0, 255, 0, 255]);
        assert_eq!(pixel(&rgba, 3, 2, 0), [255, 0, 0, 255]);
    }

    #[test]
    fn decodes_4bpp_palette_odd_width_padding() {
        let palette = [[10, 0, 0, 0], [0, 20, 0, 0], [0, 0, 30, 0], [40, 40, 40, 0]];
        let bytes = BmpBuilder::new(3, 2, 4)
            .colors_used(4)
            .palette(&palette)
            .pixels(&[0x12, 0x30, 0, 0, 0x12, 0x30, 0, 0])
            .build();
        let (width, height, rgba) = decode(&bytes);
        assert_eq!((width, height), (3, 2));
        for y in 0..2 {
            assert_eq!(pixel(&rgba, 3, 0, y), [0, 20, 0, 255]);
            assert_eq!(pixel(&rgba, 3, 1, y), [0, 0, 30, 255]);
            assert_eq!(pixel(&rgba, 3, 2, y), [40, 40, 40, 255]);
        }
    }

    #[test]
    fn decodes_8bpp_palette() {
        let palette = [[10, 0, 0, 0], [0, 20, 0, 0], [0, 0, 30, 0], [40, 40, 40, 0]];
        let bytes = BmpBuilder::new(3, 2, 8)
            .colors_used(4)
            .palette(&palette)
            .pixels(&[0, 1, 2, 0, 3, 0, 1, 0])
            .build();
        let (_, _, rgba) = decode(&bytes);
        assert_eq!(pixel(&rgba, 3, 0, 1), [10, 0, 0, 255]);
        assert_eq!(pixel(&rgba, 3, 1, 1), [0, 20, 0, 255]);
        assert_eq!(pixel(&rgba, 3, 2, 1), [0, 0, 30, 255]);
        assert_eq!(pixel(&rgba, 3, 0, 0), [40, 40, 40, 255]);
        assert_eq!(pixel(&rgba, 3, 1, 0), [10, 0, 0, 255]);
        assert_eq!(pixel(&rgba, 3, 2, 0), [0, 20, 0, 255]);
    }

    #[test]
    fn decodes_16bpp_rgb555() {
        let bytes = BmpBuilder::new(1, 1, 16)
            .pixels(&[0x00, 0x7C, 0x00, 0x00])
            .build();
        let (_, _, rgba) = decode(&bytes);
        assert_eq!(pixel(&rgba, 1, 0, 0), [255, 0, 0, 255]);
    }

    #[test]
    fn decodes_16bpp_bitfields565() {
        let bytes = BmpBuilder::new(2, 1, 16)
            .compression(3)
            .masks(0xF800, 0x07E0, 0x001F, 0)
            .pixels(&[0x00, 0xF8, 0xE0, 0x07])
            .build();
        let (_, _, rgba) = decode(&bytes);
        assert_eq!(pixel(&rgba, 2, 0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&rgba, 2, 1, 0), [0, 255, 0, 255]);
    }

    #[test]
    fn decodes_24bpp_bottom_up() {
        let bytes = BmpBuilder::new(2, 2, 24)
            .pixels(&[
                30, 20, 10, 60, 50, 40, 0, 0, // bottom file row
                90, 80, 70, 120, 110, 100, 0, 0, // top file row
            ])
            .build();
        let (_, _, rgba) = decode(&bytes);
        assert_eq!(pixel(&rgba, 2, 0, 0), [70, 80, 90, 255]);
        assert_eq!(pixel(&rgba, 2, 1, 0), [100, 110, 120, 255]);
        assert_eq!(pixel(&rgba, 2, 0, 1), [10, 20, 30, 255]);
        assert_eq!(pixel(&rgba, 2, 1, 1), [40, 50, 60, 255]);
    }

    #[test]
    fn decodes_24bpp_top_down() {
        let mut bytes = BmpBuilder::new(2, 2, 24)
            .pixels(&[
                30, 20, 10, 60, 50, 40, 0, 0, 90, 80, 70, 120, 110, 100, 0, 0,
            ])
            .build();
        bytes[22..26].copy_from_slice(&(-2i32).to_le_bytes());
        let (_, _, rgba) = decode(&bytes);
        assert_eq!(pixel(&rgba, 2, 0, 0), [10, 20, 30, 255]);
        assert_eq!(pixel(&rgba, 2, 1, 0), [40, 50, 60, 255]);
        assert_eq!(pixel(&rgba, 2, 0, 1), [70, 80, 90, 255]);
        assert_eq!(pixel(&rgba, 2, 1, 1), [100, 110, 120, 255]);
    }

    #[test]
    fn decodes_core_header_24bpp() {
        let bytes = BmpBuilder::new(2, 1, 24)
            .header_len(12)
            .pixels(&[30, 20, 10, 60, 50, 40, 0, 0])
            .build();
        let (width, height, rgba) = decode(&bytes);
        assert_eq!((width, height), (2, 1));
        assert_eq!(pixel(&rgba, 2, 0, 0), [10, 20, 30, 255]);
        assert_eq!(pixel(&rgba, 2, 1, 0), [40, 50, 60, 255]);
    }

    #[test]
    fn decodes_32bpp_rgb_forces_opaque() {
        let bytes = BmpBuilder::new(1, 1, 32)
            .pixels(&[0x44, 0x33, 0x22, 0x11])
            .build();
        let (_, _, rgba) = decode(&bytes);
        assert_eq!(pixel(&rgba, 1, 0, 0), [0x22, 0x33, 0x44, 255]);
    }

    #[test]
    fn decodes_32bpp_bitfields_alpha() {
        let bytes = BmpBuilder::new(1, 1, 32)
            .header_len(56)
            .compression(3)
            .masks(0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000)
            .pixels(&[0x33, 0x22, 0x11, 0x80])
            .build();
        let (_, _, rgba) = decode(&bytes);
        assert_eq!(pixel(&rgba, 1, 0, 0), [0x11, 0x22, 0x33, 0x80]);
    }

    #[test]
    fn decodes_40_byte_bitfields_mask_block() {
        let bytes = BmpBuilder::new(1, 1, 16)
            .compression(3)
            .masks(0x7C00, 0x03E0, 0x001F, 0)
            .pixels(&[0, 0, 0, 0])
            .build();
        assert_eq!(u32::from_le_bytes(bytes[10..14].try_into().unwrap()), 66);
        let (_, _, rgba) = decode(&bytes);
        assert_eq!(pixel(&rgba, 1, 0, 0), [0, 0, 0, 255]);
    }

    #[test]
    fn decodes_v2_masks() {
        let bytes = BmpBuilder::new(1, 1, 32)
            .header_len(52)
            .compression(3)
            .masks(0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0)
            .pixels(&[0x33, 0x22, 0x11, 0x00])
            .build();
        let (_, _, rgba) = decode(&bytes);
        assert_eq!(pixel(&rgba, 1, 0, 0), [0x11, 0x22, 0x33, 255]);
    }

    #[test]
    fn decodes_v3_alpha_mask() {
        let bytes = BmpBuilder::new(1, 1, 32)
            .header_len(56)
            .compression(3)
            .masks(0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000)
            .pixels(&[0x33, 0x22, 0x11, 0x80])
            .build();
        let (_, _, rgba) = decode(&bytes);
        assert_eq!(pixel(&rgba, 1, 0, 0), [0x11, 0x22, 0x33, 0x80]);
    }

    #[test]
    fn decodes_v4_masks() {
        let bytes = BmpBuilder::new(1, 1, 32)
            .header_len(108)
            .compression(3)
            .masks(0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000)
            .pixels(&[0x33, 0x22, 0x11, 0xFF])
            .build();
        let (_, _, rgba) = decode(&bytes);
        assert_eq!(pixel(&rgba, 1, 0, 0), [0x11, 0x22, 0x33, 0xFF]);
    }

    #[test]
    fn decodes_v5_masks() {
        let bytes = BmpBuilder::new(1, 1, 32)
            .header_len(124)
            .compression(3)
            .masks(0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000)
            .pixels(&[0x33, 0x22, 0x11, 0x40])
            .build();
        let (_, _, rgba) = decode(&bytes);
        assert_eq!(pixel(&rgba, 1, 0, 0), [0x11, 0x22, 0x33, 0x40]);
    }

    #[test]
    fn decodes_rle8() {
        let palette = [[1, 2, 3, 0], [4, 5, 6, 0], [7, 8, 9, 0], [10, 11, 12, 0]];
        let bytes = BmpBuilder::new(3, 2, 8)
            .compression(1)
            .colors_used(4)
            .palette(&palette)
            .pixels(&[0x03, 0x00, 0x00, 0x00, 0x03, 0x01, 0x00, 0x01])
            .build();
        let (width, height, rgba) = decode(&bytes);
        assert_eq!((width, height), (3, 2));
        for x in 0..3 {
            assert_eq!(pixel(&rgba, 3, x, 1), [1, 2, 3, 255]);
            assert_eq!(pixel(&rgba, 3, x, 0), [4, 5, 6, 255]);
        }
    }

    #[test]
    fn decodes_rle4() {
        let palette = [[1, 2, 3, 0], [4, 5, 6, 0], [7, 8, 9, 0], [10, 11, 12, 0]];
        let bytes = BmpBuilder::new(4, 2, 4)
            .compression(2)
            .colors_used(4)
            .palette(&palette)
            .pixels(&[0x04, 0x11, 0x00, 0x00, 0x04, 0x22, 0x00, 0x01])
            .build();
        let (_, _, rgba) = decode(&bytes);
        for x in 0..4 {
            assert_eq!(pixel(&rgba, 4, x, 1), [4, 5, 6, 255]);
            assert_eq!(pixel(&rgba, 4, x, 0), [7, 8, 9, 255]);
        }
    }

    #[test]
    fn rejects_bad_signature() {
        let mut bytes = BmpBuilder::new(1, 1, 24).pixels(&[0, 0, 0, 0]).build();
        bytes[0] = b'X';
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("bmp: bad signature")
        ));
    }

    #[test]
    fn rejects_short_file_header() {
        let mut bytes = b"BM".to_vec();
        bytes.extend_from_slice(&[0u8; 11]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("bmp: truncated data")
        ));
    }

    #[test]
    fn rejects_pixel_offset_before_metadata() {
        let mut bytes = BmpBuilder::new(1, 1, 24).pixels(&[0, 0, 0, 0]).build();
        bytes[10..14].copy_from_slice(&40u32.to_le_bytes());
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("bmp: invalid pixel offset")
        ));
    }

    #[test]
    fn rejects_pixel_offset_past_input() {
        let mut bytes = BmpBuilder::new(1, 1, 24).pixels(&[0, 0, 0, 0]).build();
        let past = (bytes.len() + 1) as u32;
        bytes[10..14].copy_from_slice(&past.to_le_bytes());
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("bmp: invalid pixel offset")
        ));
    }

    #[test]
    fn rejects_truncated_pixels() {
        let mut bytes = BmpBuilder::new(2, 2, 24).pixels(&[0u8; 16]).build();
        bytes.pop();
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("bmp: truncated pixel data")
        ));
    }

    #[test]
    fn ignores_trailing_bytes() {
        let mut bytes = BmpBuilder::new(1, 1, 24).pixels(&[30, 20, 10, 0]).build();
        bytes.extend_from_slice(&[1, 2, 3]);
        let (_, _, rgba) = decode(&bytes);
        assert_eq!(pixel(&rgba, 1, 0, 0), [10, 20, 30, 255]);
    }

    #[test]
    fn rejects_zero_width() {
        let bytes = BmpBuilder::new(0, 1, 24).build();
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("dimensions: zero")
        ));
    }

    #[test]
    fn rejects_zero_height() {
        let bytes = BmpBuilder::new(1, 0, 24).build();
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("dimensions: zero")
        ));
    }

    #[test]
    fn rejects_dimensions_over_limit() {
        let bytes = BmpBuilder::new(3, 1, 24).pixels(&[0u8; 12]).build();
        let limits = Limits {
            max_dimension: 2,
            ..Limits::default()
        };
        let err = BmpDecoder
            .decode(&bytes, &DecodeContext::new(&limits))
            .unwrap_err();
        assert!(matches!(err, Error::LimitExceeded("dimension")));
    }

    #[test]
    fn rejects_input_over_limit() {
        let bytes = BmpBuilder::new(1, 1, 24).pixels(&[0, 0, 0, 0]).build();
        let limits = Limits {
            max_input_bytes: 10,
            ..Limits::default()
        };
        let err = BmpDecoder
            .decode(&bytes, &DecodeContext::new(&limits))
            .unwrap_err();
        assert!(matches!(err, Error::LimitExceeded("input bytes")));
    }

    #[test]
    fn embedded_jpeg_and_png_need_a_registry() {
        // `decode_error` uses `DecodeContext::new`, which has no registry.
        for compression in [4, 5] {
            let bytes = BmpBuilder::new(1, 1, 0)
                .compression(compression)
                .pixels(b"payload")
                .build();
            assert!(matches!(
                decode_error(&bytes),
                Error::UnsupportedFeature("nested image")
            ));
        }
    }

    #[test]
    fn embedded_payload_dimensions_are_checked_against_limits_first() {
        let bytes = BmpBuilder::new(3, 1, 0).compression(5).build();
        let limits = Limits {
            max_dimension: 2,
            ..Limits::default()
        };
        let err = BmpDecoder
            .decode(&bytes, &DecodeContext::new(&limits))
            .unwrap_err();
        assert!(matches!(err, Error::LimitExceeded("dimension")));
    }

    #[test]
    fn rejects_alphabitfields() {
        let bytes = BmpBuilder::new(1, 1, 24).compression(6).build();
        assert!(matches!(
            decode_error(&bytes),
            Error::UnsupportedFeature("bmp: BI_ALPHABITFIELDS")
        ));
    }

    #[test]
    fn rejects_cmyk() {
        let bytes = BmpBuilder::new(1, 1, 24).compression(11).build();
        assert!(matches!(
            decode_error(&bytes),
            Error::UnsupportedFeature("bmp: CMYK")
        ));
    }

    #[test]
    fn output_is_rgba8_srgb() {
        let bytes = BmpBuilder::new(1, 1, 24).pixels(&[30, 20, 10, 0]).build();
        let object = BmpDecoder
            .decode(&bytes, &DecodeContext::new(&Limits::default()))
            .expect("decode");
        let image = object.as_image().expect("image object");
        assert_eq!(image.buffer.format, PixelFormat::Rgba8);
        assert_eq!(image.color, ColorSpace::Srgb);
    }
}
