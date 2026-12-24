//! GIF container parser: every picture, put together on the logical screen.

use primateria_core::{
    Canvas, DecodeContext, Decoder, Dispose, Error, Frame, Image, ImageBuffer, Object, PixelFormat,
    Result,
};

use crate::lzw;
use crate::reader::Reader;

/// Decodes a GIF87a/GIF89a file into `Rgba8`, an animation when it has more than one frame.
///
/// The canvas is the logical screen, transparent where no frame draws. A frame that cannot
/// be read, after the first, ends the animation and sets [`Image::more`].
#[derive(Debug, Default, Clone, Copy)]
pub struct GifDecoder;

impl Decoder for GifDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        decode_image(input, ctx).map(Object::Image)
    }
}

fn decode_image(input: &[u8], ctx: &DecodeContext<'_>) -> Result<Image> {
    ctx.limits().check_input_len(input.len())?;
    let mut reader = Reader::new(input);

    let signature = reader.take(6, "gif: invalid signature")?;
    if signature != b"GIF87a".as_slice() && signature != b"GIF89a".as_slice() {
        return Err(Error::Corrupt("gif: invalid signature"));
    }

    let width = u32::from(reader.u16_le("gif: truncated logical screen descriptor")?);
    let height = u32::from(reader.u16_le("gif: truncated logical screen descriptor")?);
    let packed = reader.byte("gif: truncated logical screen descriptor")?;
    let _background_index = reader.byte("gif: truncated logical screen descriptor")?;
    let _aspect = reader.byte("gif: truncated logical screen descriptor")?;
    let screen = (width, height);
    let mut canvas = Canvas::new(width, height, ctx.limits())?;

    let global_table = if packed & 0x80 != 0 {
        let count = 2usize << (packed & 0x07);
        Some(reader.take(3 * count, "gif: truncated global color table")?)
    } else {
        None
    };

    // Without the extension that says otherwise, it plays once.
    let mut plays = 1;
    let control = next_frame(&mut reader, &mut plays)?.ok_or(Error::Corrupt("gif: no image"))?;
    let frame = read_frame(&mut reader, screen, global_table, &control)?;
    // Not over the empty screen, to keep the colours of its transparent pixels.
    canvas.draw(frame, false, control.dispose)?;

    let mut more = false;
    // Many files end without a trailer, or with junk in its place.
    while let Ok(Some(control)) = next_frame(&mut reader, &mut plays) {
        if ctx.stops_at_first() {
            more = true;
            break;
        }
        let drawn = read_frame(&mut reader, screen, global_table, &control)
            .and_then(|frame| canvas.draw(frame, true, control.dispose));
        match drawn {
            Ok(()) => {}
            Err(error @ Error::LimitExceeded(_)) => return Err(error),
            Err(_) => {
                more = true;
                break;
            }
        }
    }
    let mut image = canvas.finish(plays)?;
    image.more = more;
    Ok(image)
}

/// What the Graphic Control Extension before a frame says of it.
struct Control {
    transparent: Option<u8>,
    delay: u32,
    dispose: Dispose,
}

/// Reads up to the next image descriptor; `None` at the trailer.
fn next_frame(reader: &mut Reader<'_>, plays: &mut u32) -> Result<Option<Control>> {
    let mut control = Control {
        transparent: None,
        delay: 0,
        dispose: Dispose::Keep,
    };
    loop {
        match reader.byte("gif: truncated block")? {
            0x21 => match reader.byte("gif: truncated block")? {
                0xF9 => {
                    let block_size = reader.byte("gif: truncated graphic control extension")?;
                    if block_size != 4 {
                        return Err(Error::Corrupt("gif: invalid graphic control extension"));
                    }
                    let packed = reader.byte("gif: truncated graphic control extension")?;
                    let delay = reader.u16_le("gif: truncated graphic control extension")?;
                    let index = reader.byte("gif: truncated graphic control extension")?;
                    let _terminator = reader.byte("gif: truncated graphic control extension")?;
                    control = Control {
                        transparent: (packed & 0x01 != 0).then_some(index),
                        delay: u32::from(delay) * 10,
                        dispose: match packed >> 2 & 0x07 {
                            2 => Dispose::Clear,
                            // Some old writers took the 3 for the third bit.
                            3 | 4 => Dispose::Restore,
                            _ => Dispose::Keep,
                        },
                    };
                }
                0xFF => {
                    let data = reader.read_sub_blocks("gif: truncated block")?;
                    let count = data
                        .strip_prefix(b"NETSCAPE2.0")
                        .or(data.strip_prefix(b"ANIMEXTS1.0"));
                    // How often it repeats after the first time; 0 is for ever.
                    if let Some(&[1, low, high, ..]) = count {
                        *plays = match u16::from_le_bytes([low, high]) {
                            0 => 0,
                            count => u32::from(count) + 1,
                        };
                    }
                }
                _ => reader.skip_sub_blocks("gif: truncated block")?,
            },
            0x2C => return Ok(Some(control)),
            0x3B => return Ok(None),
            _ => return Err(Error::Corrupt("gif: unknown block")),
        }
    }
}

/// Reads the frame whose descriptor comes next, which must lie on the `screen`.
fn read_frame(
    reader: &mut Reader<'_>,
    screen: (u32, u32),
    global: Option<&[u8]>,
    control: &Control,
) -> Result<Frame> {
    let x = u32::from(reader.u16_le("gif: truncated image descriptor")?);
    let y = u32::from(reader.u16_le("gif: truncated image descriptor")?);
    let width = u32::from(reader.u16_le("gif: truncated image descriptor")?);
    let height = u32::from(reader.u16_le("gif: truncated image descriptor")?);
    let packed = reader.byte("gif: truncated image descriptor")?;

    let table = if packed & 0x80 != 0 {
        let count = 2usize << (packed & 0x07);
        reader.take(3 * count, "gif: truncated local color table")?
    } else {
        global.ok_or(Error::Corrupt("gif: missing color table"))?
    };
    if width == 0 || height == 0 || x + width > screen.0 || y + height > screen.1 {
        return Err(Error::Corrupt("gif: frame outside logical screen"));
    }

    let mut colours: Vec<[u8; 4]> = table
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&[r, g, b]| [r, g, b, 255])
        .collect();
    let transparent = control.transparent.map(usize::from);
    if let Some(colour) = transparent.and_then(|index| colours.get_mut(index)) {
        colour[3] = 0;
    }

    let min_code_size = reader.byte("gif: truncated image data")?;
    let payload = reader.read_sub_blocks("gif: truncated image data")?;
    let (columns, rows) = (width as usize, height as usize);
    let bytes = ImageBuffer::expected_len(width, height, PixelFormat::Rgba8)
        .ok_or(Error::LimitExceeded("pixels"))?;
    let indices = lzw::decode(min_code_size, &payload, bytes / 4)?;

    let mut rgba = vec![0u8; bytes];
    let order: Vec<usize> = if packed & 0x40 != 0 {
        [(0, 8), (4, 8), (2, 4), (1, 2)]
            .into_iter()
            .flat_map(|(start, step)| (start..rows).step_by(step))
            .collect()
    } else {
        (0..rows).collect()
    };
    for (row, indices) in order.into_iter().zip(indices.chunks_exact(columns)) {
        let row = &mut rgba[row * columns * 4..(row + 1) * columns * 4];
        for (pixel, &index) in row.as_chunks_mut().0.iter_mut().zip(indices) {
            *pixel = *colours
                .get(usize::from(index))
                .ok_or(Error::Corrupt("gif: palette index out of range"))?;
        }
    }
    Ok(Frame {
        x,
        y,
        delay: control.delay,
        buffer: ImageBuffer::rgba8(width, height, rgba)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use primateria_core::{ColorSpace, Limits};

    struct GifBuilder {
        width: u16,
        height: u16,
        global: Vec<[u8; 3]>,
        extras: Vec<u8>,
        image: Vec<u8>,
    }

    impl GifBuilder {
        fn new(width: u16, height: u16) -> Self {
            GifBuilder {
                width,
                height,
                global: Vec::new(),
                extras: Vec::new(),
                image: Vec::new(),
            }
        }

        fn global_table(mut self, entries: &[[u8; 3]]) -> Self {
            self.global = entries.to_vec();
            self
        }

        fn gce(mut self, packed: u8, transparent_index: u8) -> Self {
            self.extras
                .extend_from_slice(&[0x21, 0xF9, 0x04, packed, 0, 0, transparent_index, 0]);
            self
        }

        fn comment(mut self, data: &[u8]) -> Self {
            self.extras.push(0x21);
            self.extras.push(0xFE);
            push_sub_blocks(&mut self.extras, data);
            self
        }

        fn application(mut self, identifier: &[u8], data: &[u8]) -> Self {
            self.extras.push(0x21);
            self.extras.push(0xFF);
            self.extras.push(identifier.len() as u8);
            self.extras.extend_from_slice(identifier);
            push_sub_blocks(&mut self.extras, data);
            self
        }

        #[allow(clippy::too_many_arguments)]
        fn image(
            mut self,
            left: u16,
            top: u16,
            width: u16,
            height: u16,
            packed: u8,
            indices: &[u8],
            min_code_size: u8,
        ) -> Self {
            self.image = self.descriptor(left, top, width, height, packed);
            self.image.push(min_code_size);
            let payload = crate::lzw::encode(min_code_size, indices);
            push_sub_blocks(&mut self.image, &payload);
            self
        }

        #[allow(clippy::too_many_arguments)]
        fn image_with_local_table(
            mut self,
            left: u16,
            top: u16,
            width: u16,
            height: u16,
            packed: u8,
            table: &[[u8; 3]],
            indices: &[u8],
            min_code_size: u8,
        ) -> Self {
            let table_len = table.len().max(1).next_power_of_two().max(2);
            let size_field = (table_len.trailing_zeros() - 1) as u8;
            self.image = self.descriptor(left, top, width, height, packed | 0x80 | size_field);
            for index in 0..table_len {
                let entry = table.get(index).copied().unwrap_or([0, 0, 0]);
                self.image.extend_from_slice(&entry);
            }
            self.image.push(min_code_size);
            let payload = crate::lzw::encode(min_code_size, indices);
            push_sub_blocks(&mut self.image, &payload);
            self
        }

        #[allow(clippy::too_many_arguments)]
        fn image_raw(
            mut self,
            left: u16,
            top: u16,
            width: u16,
            height: u16,
            packed: u8,
            min_code_size: u8,
            payload: &[u8],
        ) -> Self {
            self.image = self.descriptor(left, top, width, height, packed);
            self.image.push(min_code_size);
            push_sub_blocks(&mut self.image, payload);
            self
        }

        fn descriptor(&self, left: u16, top: u16, width: u16, height: u16, packed: u8) -> Vec<u8> {
            let mut out = vec![0x2C];
            out.extend_from_slice(&left.to_le_bytes());
            out.extend_from_slice(&top.to_le_bytes());
            out.extend_from_slice(&width.to_le_bytes());
            out.extend_from_slice(&height.to_le_bytes());
            out.push(packed);
            out
        }

        fn build(self) -> Vec<u8> {
            let table_len = if self.global.is_empty() {
                0
            } else {
                self.global.len().next_power_of_two().max(2)
            };
            let packed = if table_len == 0 {
                0
            } else {
                0x80 | 0x70 | (table_len.trailing_zeros() - 1) as u8
            };

            let mut out = Vec::new();
            out.extend_from_slice(b"GIF89a");
            out.extend_from_slice(&self.width.to_le_bytes());
            out.extend_from_slice(&self.height.to_le_bytes());
            out.push(packed);
            out.push(0);
            out.push(0);
            for index in 0..table_len {
                let entry = self.global.get(index).copied().unwrap_or([0, 0, 0]);
                out.extend_from_slice(&entry);
            }
            out.extend_from_slice(&self.extras);
            out.extend_from_slice(&self.image);
            out.push(0x3B);
            out
        }
    }

    fn push_sub_blocks(out: &mut Vec<u8>, data: &[u8]) {
        for chunk in data.chunks(255) {
            out.push(chunk.len() as u8);
            out.extend_from_slice(chunk);
        }
        out.push(0);
    }

    fn raw_codes(codes: &[(u32, u8)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut acc = 0u64;
        let mut bits = 0u8;
        for &(code, width) in codes {
            acc |= u64::from(code) << bits;
            bits += width;
            while bits >= 8 {
                bytes.push(acc as u8);
                acc >>= 8;
                bits -= 8;
            }
        }
        if bits > 0 {
            bytes.push(acc as u8);
        }
        bytes
    }

    fn decode_gif(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let object = GifDecoder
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
        GifDecoder
            .decode(bytes, &DecodeContext::new(&Limits::default()))
            .expect_err("must fail")
    }

    fn table_offset(builder: &GifBuilder) -> usize {
        let table_len = if builder.global.is_empty() {
            0
        } else {
            builder.global.len().next_power_of_two().max(2)
        };
        6 + 7 + table_len * 3
    }

    #[test]
    fn decodes_a_global_colour_table_frame() {
        let bytes = GifBuilder::new(3, 2)
            .global_table(&[[255, 0, 0], [0, 255, 0], [0, 0, 255]])
            .image(0, 0, 3, 2, 0, &[0, 1, 2, 2, 1, 0], 2)
            .build();
        let (width, height, rgba) = decode_gif(&bytes);
        assert_eq!((width, height), (3, 2));
        assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&rgba[8..12], &[0, 0, 255, 255]);
        assert_eq!(&rgba[20..24], &[255, 0, 0, 255]);
    }

    #[test]
    fn prefers_the_local_colour_table() {
        let bytes = GifBuilder::new(2, 1)
            .global_table(&[[1, 1, 1], [2, 2, 2]])
            .image_with_local_table(0, 0, 2, 1, 0, &[[9, 8, 7], [6, 5, 4]], &[0, 1], 2)
            .build();
        let (_, _, rgba) = decode_gif(&bytes);
        assert_eq!(&rgba[0..4], &[9, 8, 7, 255]);
        assert_eq!(&rgba[4..8], &[6, 5, 4, 255]);
    }

    #[test]
    fn applies_graphic_control_transparency() {
        let bytes = GifBuilder::new(2, 1)
            .global_table(&[[0, 0, 0], [255, 255, 255]])
            .gce(0x01, 1)
            .image(0, 0, 2, 1, 0, &[1, 0], 2)
            .build();
        let (_, _, rgba) = decode_gif(&bytes);
        assert_eq!(&rgba[0..4], &[255, 255, 255, 0]);
        assert_eq!(&rgba[4..8], &[0, 0, 0, 255]);
    }

    #[test]
    fn deinterlaces_rows() {
        // Height 9 covers every pass: 0,8 / 4 / 2,6 / 1,3,5,7. The stream is in
        // pass order, so row r's colour (r % 4) appears at its pass position.
        let indices: Vec<u8> = [0u8, 0, 0, 2, 2, 1, 3, 1, 3].to_vec();
        let bytes = GifBuilder::new(1, 9)
            .global_table(&[[0, 0, 0], [255, 0, 0], [0, 255, 0], [0, 0, 255]])
            .image(0, 0, 1, 9, 0x40, &indices, 2)
            .build();
        let (_, _, rgba) = decode_gif(&bytes);
        for row in 0..9 {
            let expected = [[0, 0, 0], [255, 0, 0], [0, 255, 0], [0, 0, 255]][row % 4];
            assert_eq!(
                &rgba[row * 4..row * 4 + 4],
                &[expected[0], expected[1], expected[2], 255]
            );
        }
    }

    #[test]
    fn places_the_frame_at_its_offset() {
        let bytes = GifBuilder::new(4, 3)
            .global_table(&[[255, 0, 0]])
            .image(1, 1, 2, 1, 0, &[0, 0], 2)
            .build();
        let (_, _, rgba) = decode_gif(&bytes);
        assert_eq!(&rgba[0..4], &[0, 0, 0, 0]);
        assert_eq!(&rgba[20..24], &[255, 0, 0, 255]); // (x=1, y=1) in a 4-wide canvas
        assert_eq!(&rgba[24..28], &[255, 0, 0, 255]); // (x=2, y=1)
        assert_eq!(&rgba[28..32], &[0, 0, 0, 0]); // (x=3, y=1), outside the frame
        assert_eq!(&rgba[32..36], &[0, 0, 0, 0]);
    }

    #[test]
    fn skips_extension_blocks_before_the_image() {
        let bytes = GifBuilder::new(1, 1)
            .global_table(&[[1, 2, 3]])
            .comment(b"hello")
            .application(b"NETSCAPE2.0", &[1, 0, 0])
            .image(0, 0, 1, 1, 0, &[0], 2)
            .build();
        let (_, _, rgba) = decode_gif(&bytes);
        assert_eq!(&rgba[0..4], &[1, 2, 3, 255]);
    }

    #[test]
    fn output_is_rgba8_srgb() {
        let bytes = GifBuilder::new(1, 1)
            .global_table(&[[1, 2, 3]])
            .image(0, 0, 1, 1, 0, &[0], 2)
            .build();
        let object = GifDecoder
            .decode(&bytes, &DecodeContext::new(&Limits::default()))
            .unwrap();
        let image = object.as_image().unwrap();
        assert_eq!(image.buffer.format, PixelFormat::Rgba8);
        assert_eq!(image.color, ColorSpace::Srgb);
    }

    #[test]
    fn rejects_bad_signature() {
        let mut bytes = GifBuilder::new(1, 1)
            .global_table(&[[1, 2, 3]])
            .image(0, 0, 1, 1, 0, &[0], 2)
            .build();
        bytes[0] = b'X';
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("gif: invalid signature")
        ));
    }

    #[test]
    fn rejects_truncated_logical_screen_descriptor() {
        let bytes = GifBuilder::new(1, 1)
            .global_table(&[[1, 2, 3]])
            .image(0, 0, 1, 1, 0, &[0], 2)
            .build();
        assert!(matches!(
            decode_error(&bytes[..12]),
            Error::Corrupt("gif: truncated logical screen descriptor")
        ));
    }

    #[test]
    fn rejects_truncated_global_color_table() {
        let builder = GifBuilder::new(1, 1)
            .global_table(&[[1, 2, 3], [4, 5, 6], [7, 8, 9], [10, 11, 12]])
            .image(0, 0, 1, 1, 0, &[0], 2);
        let bytes = builder.build();
        assert!(matches!(
            decode_error(&bytes[..24]),
            Error::Corrupt("gif: truncated global color table")
        ));
    }

    #[test]
    fn rejects_missing_color_table() {
        let bytes = GifBuilder::new(1, 1).image(0, 0, 1, 1, 0, &[0], 2).build();
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("gif: missing color table")
        ));
    }

    #[test]
    fn rejects_unknown_block() {
        let builder = GifBuilder::new(1, 1).global_table(&[[1, 2, 3]]);
        let mut bytes = builder.build();
        let offset = 6 + 7 + 2 * 3;
        bytes.insert(offset, 0x99);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("gif: unknown block")
        ));
    }

    #[test]
    fn rejects_no_image() {
        let bytes = GifBuilder::new(1, 1).global_table(&[[1, 2, 3]]).build();
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("gif: no image")
        ));
    }

    #[test]
    fn rejects_truncated_image_descriptor() {
        let builder =
            GifBuilder::new(1, 1)
                .global_table(&[[1, 2, 3]])
                .image(0, 0, 1, 1, 0, &[0], 2);
        let offset = table_offset(&builder);
        let bytes = builder.build();
        assert!(matches!(
            decode_error(&bytes[..offset + 5]),
            Error::Corrupt("gif: truncated image descriptor")
        ));
    }

    #[test]
    fn rejects_truncated_local_color_table() {
        let builder = GifBuilder::new(1, 1)
            .global_table(&[[1, 2, 3]])
            .image_with_local_table(
                0,
                0,
                1,
                1,
                0,
                &[[4, 5, 6], [7, 8, 9], [10, 11, 12], [13, 14, 15]],
                &[0],
                2,
            );
        let mut bytes = builder.build();
        let offset = 6 + 7 + 2 * 3;
        bytes[offset + 9] = 0x83; // request 16 entries, only 4 present
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("gif: truncated local color table")
        ));
    }

    #[test]
    fn rejects_frame_outside_logical_screen() {
        let bytes = GifBuilder::new(2, 1)
            .global_table(&[[1, 2, 3], [4, 5, 6]])
            .image(1, 0, 2, 1, 0, &[0, 0], 2)
            .build();
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("gif: frame outside logical screen")
        ));
    }

    #[test]
    fn rejects_zero_frame_size() {
        let bytes = GifBuilder::new(2, 1)
            .global_table(&[[1, 2, 3], [4, 5, 6]])
            .image(0, 0, 0, 1, 0, &[], 2)
            .build();
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("gif: frame outside logical screen")
        ));
    }

    #[test]
    fn rejects_invalid_graphic_control_extension() {
        let builder = GifBuilder::new(1, 1)
            .global_table(&[[1, 2, 3]])
            .gce(0x01, 0)
            .image(0, 0, 1, 1, 0, &[0], 2);
        let mut bytes = builder.build();
        let offset = 6 + 7 + 2 * 3;
        bytes[offset + 2] = 3;
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("gif: invalid graphic control extension")
        ));
    }

    #[test]
    fn rejects_truncated_graphic_control_extension() {
        let builder = GifBuilder::new(1, 1)
            .global_table(&[[1, 2, 3]])
            .gce(0x01, 0)
            .image(0, 0, 1, 1, 0, &[0], 2);
        let offset = 6 + 7 + 2 * 3;
        let bytes = builder.build();
        assert!(matches!(
            decode_error(&bytes[..offset + 7]),
            Error::Corrupt("gif: truncated graphic control extension")
        ));
    }

    #[test]
    fn rejects_truncated_image_data() {
        let mut bytes = GifBuilder::new(1, 1)
            .global_table(&[[1, 2, 3]])
            .image(0, 0, 1, 1, 0, &[0], 2)
            .build();
        // Remove the sub-block terminator that sits just before the trailer.
        bytes.remove(bytes.len() - 2);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("gif: truncated image data")
        ));
    }

    #[test]
    fn rejects_invalid_lzw_code_size() {
        let bytes = GifBuilder::new(1, 1)
            .global_table(&[[1, 2, 3]])
            .image(0, 0, 1, 1, 0, &[0], 1)
            .build();
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("gif: invalid LZW code size")
        ));
    }

    #[test]
    fn rejects_invalid_lzw_code() {
        let bytes = GifBuilder::new(1, 1)
            .global_table(&[[1, 2, 3]])
            .image_raw(0, 0, 1, 1, 0, 2, &raw_codes(&[(6, 3)]))
            .build();
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("gif: invalid LZW code")
        ));
    }

    #[test]
    fn rejects_palette_index_out_of_range() {
        let bytes = GifBuilder::new(1, 1)
            .global_table(&[[1, 2, 3], [4, 5, 6]])
            .image(0, 0, 1, 1, 0, &[3], 2)
            .build();
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("gif: palette index out of range")
        ));
    }

    #[test]
    fn rejects_zero_screen_dimension() {
        let bytes = GifBuilder::new(0, 4)
            .global_table(&[[1, 2, 3]])
            .image(0, 0, 0, 0, 0, &[], 2)
            .build();
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("dimensions: zero")
        ));
    }

    #[test]
    fn rejects_dimensions_over_limit() {
        let bytes = GifBuilder::new(3, 1)
            .global_table(&[[1, 2, 3]])
            .image(0, 0, 3, 1, 0, &[0, 0, 0], 2)
            .build();
        let limits = Limits {
            max_dimension: 2,
            ..Limits::default()
        };
        let err = GifDecoder
            .decode(&bytes, &DecodeContext::new(&limits))
            .unwrap_err();
        assert!(matches!(err, Error::LimitExceeded("dimension")));
    }

    #[test]
    fn rejects_pixels_over_limit() {
        let bytes = GifBuilder::new(2, 2)
            .global_table(&[[1, 2, 3]])
            .image(0, 0, 2, 2, 0, &[0, 0, 0, 0], 2)
            .build();
        let limits = Limits {
            max_pixels: 3,
            ..Limits::default()
        };
        let err = GifDecoder
            .decode(&bytes, &DecodeContext::new(&limits))
            .unwrap_err();
        assert!(matches!(err, Error::LimitExceeded("pixels")));
    }

    #[test]
    fn rejects_input_over_limit() {
        let bytes = GifBuilder::new(1, 1)
            .global_table(&[[1, 2, 3]])
            .image(0, 0, 1, 1, 0, &[0], 2)
            .build();
        let limits = Limits {
            max_input_bytes: 10,
            ..Limits::default()
        };
        let err = GifDecoder
            .decode(&bytes, &DecodeContext::new(&limits))
            .unwrap_err();
        assert!(matches!(err, Error::LimitExceeded("input bytes")));
    }
}
