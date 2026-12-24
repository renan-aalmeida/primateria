//! GIF89a writer: a picture, or an animation of what each frame changes.

use std::ops::Range;

use primateria_core::{
    Animation, EncodeOptions, Encoder, Error, Frame, ImageBuffer, Object, PixelFormat, Result,
    Sequence,
};

use crate::lzw;
use crate::palette::{self, IndexedImage};

#[derive(Debug, Default, Clone, Copy)]
pub struct GifEncoder;

impl Encoder for GifEncoder {
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let image = obj.image()?;
        let animation = match &image.sequence {
            Some(Sequence::Animation(animation)) => Some(animation),
            _ => None,
        };
        encode_image(&image.buffer, animation)
    }
}

/// Writes a deterministic GIF89a file: `buffer` with the global table, then the frames of
/// `animation`, each with a table of its own.
///
/// `Corrupt("dimensions: zero")` for a zero axis;
/// `LimitExceeded("gif: dimension")` above `u16::MAX`;
/// `Corrupt("gif: pixel data size mismatch")` when `data.len()` does not match
/// the format's expected size.
pub(crate) fn encode_image(buffer: &ImageBuffer, animation: Option<&Animation>) -> Result<Vec<u8>> {
    let (width, height) = (buffer.width, buffer.height);
    if width == 0 || height == 0 {
        return Err(Error::Corrupt("dimensions: zero"));
    }
    if width > u32::from(u16::MAX) || height > u32::from(u16::MAX) {
        return Err(Error::LimitExceeded("gif: dimension"));
    }
    let expected = ImageBuffer::expected_len(width, height, buffer.format)
        .ok_or(Error::Corrupt("gif: pixel data size mismatch"))?;
    if buffer.data.len() != expected {
        return Err(Error::Corrupt("gif: pixel data size mismatch"));
    }

    let rgba = buffer.to_format(PixelFormat::Rgba8)?;
    let indexed = palette::index_pixels(&rgba.data);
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

    match animation {
        Some(animation) => {
            animation.check(width, height)?;
            push_animation(&mut out, width, rgba.into_owned().data, indexed, animation)?;
        }
        None => push_picture(&mut out, [0, 0, width, height], &indexed, 0, 0, false),
    }
    out.push(0x3B);

    Ok(out)
}

/// How a picture goes in its Graphic Control Extension: it stays, or its rectangle becomes
/// transparent before the next.
const KEEP: u8 = 1;
const CLEAR: u8 = 2;

/// The first picture is `canvas`, which `indexed` was made from; `animation` has the rest.
///
/// A GIF pixel is opaque or leaves what is there. So what a frame does not change is
/// transparent, which also saves the table its colours. To make a pixel transparent again,
/// the picture before is cleared, and both are then drawn whole.
fn push_animation(
    out: &mut Vec<u8>,
    width: u32,
    mut canvas: Vec<u8>,
    indexed: IndexedImage,
    animation: &Animation,
) -> Result<()> {
    if animation.plays != 1 {
        // How often it repeats after the first time; 0 is for ever.
        let repeats = animation.plays.saturating_sub(1).min(u32::from(u16::MAX)) as u16;
        out.extend_from_slice(b"\x21\xFF\x0BNETSCAPE2.0\x03\x01");
        out.extend_from_slice(&repeats.to_le_bytes());
        out.push(0);
    }
    let whole = [0, 0, width, (canvas.len() / 4) as u32 / width];
    let mut picture = (whole, indexed);
    let mut delay = animation.delay;
    let mut late = 0;
    let mut local = false;
    for next in animation.frames.iter().map(Some).chain([None]) {
        let mut new = match next {
            Some(frame) => {
                frame
                    .buffer
                    .to_format(PixelFormat::Rgba8)?
                    .into_owned()
                    .data
            }
            None => Vec::new(),
        };
        let clears = next.is_some_and(|frame| {
            let rows = rows(frame, width).zip(new.chunks_exact(frame.buffer.width as usize * 4));
            rows.into_iter().any(|(range, new)| {
                let pixels = canvas[range]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(new.as_chunks::<4>().0);
                pixels
                    .into_iter()
                    .any(|(old, new)| is_opaque(old) && !is_opaque(new))
            })
        });
        if clears && picture.0 != whole {
            picture = (whole, palette::index_pixels(&canvas));
        }
        let dispose = if clears { CLEAR } else { KEEP };
        push_picture(
            out,
            picture.0,
            &picture.1,
            hundredths(delay, &mut late),
            dispose,
            local,
        );
        local = true;

        let Some(frame) = next else { break };
        delay = frame.delay;
        let buffer = &frame.buffer;
        for (range, new) in rows(frame, width).zip(new.chunks_exact_mut(buffer.width as usize * 4))
        {
            let old = canvas[range].as_chunks_mut::<4>().0;
            for (old, new) in old.iter_mut().zip(new.as_chunks_mut::<4>().0) {
                let is_same = is_opaque(old) && is_opaque(new) && old[..3] == new[..3];
                *old = *new;
                if is_same {
                    new[3] = 0;
                }
            }
        }
        picture = if clears {
            (whole, palette::index_pixels(&canvas))
        } else {
            let mut indexed = palette::index_pixels(&new);
            if indexed.colours == 256 {
                // They all fit without the transparency.
                let all = palette::index_pixels(&buffer.to_format(PixelFormat::Rgba8)?.data);
                if all.colours == 256 && !all.has_transparency {
                    indexed = all;
                }
            }
            ([frame.x, frame.y, buffer.width, buffer.height], indexed)
        };
    }
    Ok(())
}

/// As `palette::index_pixels` sees it.
fn is_opaque(pixel: &[u8; 4]) -> bool {
    pixel[3] >= 128
}

/// Where the rows of `frame` are in the bytes of an RGBA canvas `width` pixels wide.
fn rows(frame: &Frame, width: u32) -> impl Iterator<Item = Range<usize>> {
    let (row, length) = (width as usize * 4, frame.buffer.width as usize * 4);
    let first = frame.y as usize * row + frame.x as usize * 4;
    (0..frame.buffer.height as usize).map(move |y| first + y * row..first + y * row + length)
}

/// `delay` milliseconds in the hundredths of a second that GIF has. `late` is how far the
/// frames so far ran short, which the next make up for.
fn hundredths(delay: u32, late: &mut i64) -> u16 {
    let exact = i64::from(delay) + *late;
    // Browsers show a frame of 10 ms or less for 100 ms.
    let least = if delay > 10 { 2 } else { 0 };
    let hundredths = ((exact + 5) / 10).clamp(least, i64::from(u16::MAX));
    *late = (exact - hundredths * 10).clamp(-5, 5);
    hundredths as u16
}

/// A Graphic Control Extension and the picture at `[x, y, width, height]`, which the
/// caller has checked are below 65536. Its table is written before it if `local`.
fn push_picture(
    out: &mut Vec<u8>,
    place: [u32; 4],
    indexed: &IndexedImage,
    delay: u16,
    dispose: u8,
    local: bool,
) {
    let table = &indexed.table;
    debug_assert_eq!(table.entries.len(), usize::from(table.table_len));

    out.extend_from_slice(&[0x21, 0xF9, 0x04]);
    out.push(dispose << 2 | u8::from(indexed.has_transparency));
    out.extend_from_slice(&delay.to_le_bytes());
    out.extend_from_slice(&[indexed.transparent_index, 0x00]);

    out.push(0x2C);
    for value in place {
        out.extend_from_slice(&(value as u16).to_le_bytes());
    }
    if local {
        out.push(0x80 | table.size_field);
        out.extend_from_slice(table.entries.as_flattened());
    } else {
        out.push(0x00);
    }

    let min_code_size = (table.size_field + 1).max(2);
    out.push(min_code_size);
    let payload = lzw::encode(min_code_size, &indexed.indices);
    for chunk in payload.chunks(255) {
        out.push(chunk.len() as u8);
        out.extend_from_slice(chunk);
    }
    out.push(0x00);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::GifDecoder;
    use primateria_core::{DecodeContext, Decoder, Image, Limits};

    /// Built field by field so the error tests can pass malformed buffers.
    fn raw(width: u32, height: u32, format: PixelFormat, data: &[u8]) -> ImageBuffer {
        ImageBuffer {
            width,
            height,
            format,
            data: data.to_vec(),
        }
    }

    fn encode(width: u32, height: u32, format: PixelFormat, data: Vec<u8>) -> Vec<u8> {
        encode_image(&raw(width, height, format, &data), None).expect("encode")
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
            encode_image(&raw(0, 1, PixelFormat::Rgba8, &[]), None),
            Err(Error::Corrupt("dimensions: zero"))
        ));
        assert!(matches!(
            encode_image(&raw(1, 0, PixelFormat::Rgba8, &[]), None),
            Err(Error::Corrupt("dimensions: zero"))
        ));
    }

    #[test]
    fn rejects_dimension_above_u16_max() {
        assert!(matches!(
            encode_image(&raw(65_536, 1, PixelFormat::Rgba8, &[]), None),
            Err(Error::LimitExceeded("gif: dimension"))
        ));
        assert!(matches!(
            encode_image(&raw(1, 65_536, PixelFormat::Rgba8, &[]), None),
            Err(Error::LimitExceeded("gif: dimension"))
        ));
    }

    #[test]
    fn rejects_pixel_data_size_mismatch() {
        assert!(matches!(
            encode_image(&raw(2, 2, PixelFormat::Rgba8, &[0; 15]), None),
            Err(Error::Corrupt("gif: pixel data size mismatch"))
        ));
        assert!(matches!(
            encode_image(&raw(1, 1, PixelFormat::Rgb8, &[0; 2]), None),
            Err(Error::Corrupt("gif: pixel data size mismatch"))
        ));
    }
}
