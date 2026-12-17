//! RLE8 / RLE4 expansion onto an opaque black canvas.

use primateria_core::{Error, Result};

use crate::palette::Palette;

fn next(input: &[u8], pos: &mut usize) -> Result<u8> {
    let byte = input
        .get(*pos)
        .copied()
        .ok_or(Error::Corrupt("bmp: truncated RLE data"))?;
    *pos += 1;
    Ok(byte)
}

fn write_pixel(out: &mut [u8], width: usize, height: usize, x: usize, row: usize, rgb: [u8; 3]) {
    let offset = ((height - 1 - row) * width + x) * 4;
    out[offset..offset + 3].copy_from_slice(&rgb);
    out[offset + 3] = 255;
}

/// Expands the RLE stream `input[start..]` onto an opaque black canvas.
///
/// Every pixel starts as `(0, 0, 0, 255)`; rows are bottom-up (`top_down` is
/// rejected before this is called). A dangling control/pair byte, a short
/// literal run, a missing pad byte, or EOF before the last row is complete is
/// `Corrupt("bmp: truncated RLE data")`; an index past the palette is
/// `Corrupt("bmp: palette index out of range")`. Returns `width * height * 4`
/// bytes.
pub(crate) fn decode_rle(
    input: &[u8],
    start: usize,
    width: u32,
    height: u32,
    bpp: u16,
    palette: &Palette,
) -> Result<Vec<u8>> {
    let total = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .and_then(|bytes| usize::try_from(bytes).ok())
        .ok_or(Error::Corrupt("bmp: truncated RLE data"))?;
    let mut out = vec![0u8; total];
    for pixel in out.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }

    let width = width as usize;
    let height = height as usize;
    let mut pos = start;
    let mut x = 0usize;
    let mut row = 0usize;

    loop {
        let control = match input.get(pos).copied() {
            Some(byte) => {
                pos += 1;
                byte
            }
            None => {
                if row >= height || (row + 1 == height && x >= width) {
                    return Ok(out);
                }
                return Err(Error::Corrupt("bmp: truncated RLE data"));
            }
        };

        if control > 0 {
            let index = next(input, &mut pos)?;
            for step in 0..usize::from(control) {
                if x >= width {
                    break;
                }
                let index = if bpp == 4 {
                    if step % 2 == 0 {
                        index >> 4
                    } else {
                        index & 0x0F
                    }
                } else {
                    index
                };
                let rgb = palette.get(usize::from(index))?;
                write_pixel(&mut out, width, height, x, row, rgb);
                x += 1;
            }
            continue;
        }

        let code = next(input, &mut pos)?;
        match code {
            0 => {
                x = 0;
                row += 1;
                if row >= height {
                    return Ok(out);
                }
            }
            1 => return Ok(out),
            2 => {
                let dx = usize::from(next(input, &mut pos)?);
                let dy = usize::from(next(input, &mut pos)?);
                x = x.saturating_add(dx).min(width);
                row = row.saturating_add(dy).min(height);
                if row >= height {
                    return Ok(out);
                }
            }
            literal => {
                let literal = usize::from(literal);
                let data_len = if bpp == 4 {
                    literal.div_ceil(2)
                } else {
                    literal
                };
                let end = pos
                    .checked_add(data_len)
                    .ok_or(Error::Corrupt("bmp: truncated RLE data"))?;
                if end > input.len() {
                    return Err(Error::Corrupt("bmp: truncated RLE data"));
                }
                let data = &input[pos..end];
                pos = end;
                if data_len % 2 == 1 {
                    next(input, &mut pos)?;
                }
                for step in 0..literal {
                    if x >= width {
                        break;
                    }
                    let index = if bpp == 4 {
                        let byte = data[step / 2];
                        if step % 2 == 0 {
                            byte >> 4
                        } else {
                            byte & 0x0F
                        }
                    } else {
                        data[step]
                    };
                    let rgb = palette.get(usize::from(index))?;
                    write_pixel(&mut out, width, height, x, row, rgb);
                    x += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::read_palette;

    fn palette4() -> Palette {
        let bytes = [3u8, 2, 1, 0, 6, 5, 4, 0, 9, 8, 7, 0, 12, 11, 10, 0];
        read_palette(&bytes, 0, 4, 8, 4, bytes.len()).expect("palette")
    }

    fn decode(stream: &[u8], width: u32, height: u32, bpp: u16) -> Result<Vec<u8>> {
        decode_rle(stream, 0, width, height, bpp, &palette4())
    }

    fn pixel(rgba: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
        let offset = (y * width + x) * 4;
        rgba[offset..offset + 4]
            .try_into()
            .expect("four channel pixel")
    }

    const BLACK: [u8; 4] = [0, 0, 0, 255];

    #[test]
    fn decodes_rle8_run() {
        let rgba = decode(&[0x03, 0x01, 0x00, 0x01], 3, 1, 8).expect("decode");
        for x in 0..3 {
            assert_eq!(pixel(&rgba, 3, x, 0), [4, 5, 6, 255]);
        }
    }

    #[test]
    fn decodes_rle4_alternating_nibbles() {
        let rgba = decode(&[0x02, 0x12, 0x00, 0x01], 2, 1, 4).expect("decode");
        assert_eq!(pixel(&rgba, 2, 0, 0), [4, 5, 6, 255]);
        assert_eq!(pixel(&rgba, 2, 1, 0), [7, 8, 9, 255]);
    }

    #[test]
    fn decodes_rle8_absolute_run_with_padding() {
        let rgba = decode(&[0x00, 0x03, 0, 1, 2, 0x00, 0x00, 0x01], 3, 1, 8).expect("decode");
        assert_eq!(pixel(&rgba, 3, 0, 0), [1, 2, 3, 255]);
        assert_eq!(pixel(&rgba, 3, 1, 0), [4, 5, 6, 255]);
        assert_eq!(pixel(&rgba, 3, 2, 0), [7, 8, 9, 255]);
    }

    #[test]
    fn decodes_rle4_absolute_run_with_padding() {
        let even = decode(&[0x00, 0x03, 0x12, 0x30, 0x00, 0x01], 3, 1, 4).expect("decode");
        assert_eq!(pixel(&even, 3, 0, 0), [4, 5, 6, 255]);
        assert_eq!(pixel(&even, 3, 1, 0), [7, 8, 9, 255]);
        assert_eq!(pixel(&even, 3, 2, 0), [10, 11, 12, 255]);

        let odd =
            decode(&[0x00, 0x05, 0x12, 0x30, 0x10, 0x00, 0x00, 0x01], 5, 1, 4).expect("decode");
        assert_eq!(pixel(&odd, 5, 0, 0), [4, 5, 6, 255]);
        assert_eq!(pixel(&odd, 5, 1, 0), [7, 8, 9, 255]);
        assert_eq!(pixel(&odd, 5, 2, 0), [10, 11, 12, 255]);
        assert_eq!(pixel(&odd, 5, 3, 0), [1, 2, 3, 255]);
        assert_eq!(pixel(&odd, 5, 4, 0), [4, 5, 6, 255]);
    }

    #[test]
    fn eol_starts_next_row() {
        let stream = [0x02, 0x01, 0x00, 0x00, 0x02, 0x02, 0x00, 0x01];
        let rgba = decode(&stream, 2, 2, 8).expect("decode");
        assert_eq!(pixel(&rgba, 2, 0, 1), [4, 5, 6, 255]);
        assert_eq!(pixel(&rgba, 2, 1, 1), [4, 5, 6, 255]);
        assert_eq!(pixel(&rgba, 2, 0, 0), [7, 8, 9, 255]);
        assert_eq!(pixel(&rgba, 2, 1, 0), [7, 8, 9, 255]);
    }

    #[test]
    fn eob_before_last_row_leaves_black() {
        let rgba = decode(&[0x02, 0x01, 0x00, 0x01], 2, 2, 8).expect("decode");
        assert_eq!(pixel(&rgba, 2, 0, 1), [4, 5, 6, 255]);
        assert_eq!(pixel(&rgba, 2, 1, 1), [4, 5, 6, 255]);
        assert_eq!(pixel(&rgba, 2, 0, 0), BLACK);
        assert_eq!(pixel(&rgba, 2, 1, 0), BLACK);
    }

    #[test]
    fn delta_skips_pixels_as_opaque_black() {
        let stream = [0x00, 0x02, 0x01, 0x01, 0x01, 0x02, 0x00, 0x01];
        let rgba = decode(&stream, 2, 2, 8).expect("decode");
        assert_eq!(pixel(&rgba, 2, 0, 0), BLACK);
        assert_eq!(pixel(&rgba, 2, 1, 0), [7, 8, 9, 255]);
        assert_eq!(pixel(&rgba, 2, 0, 1), BLACK);
        assert_eq!(pixel(&rgba, 2, 1, 1), BLACK);
    }

    #[test]
    fn run_clamped_at_row_end() {
        let rgba = decode(&[0x05, 0x01], 2, 1, 8).expect("decode");
        assert_eq!(pixel(&rgba, 2, 0, 0), [4, 5, 6, 255]);
        assert_eq!(pixel(&rgba, 2, 1, 0), [4, 5, 6, 255]);
    }

    #[test]
    fn truncated_pair_is_truncated_rle_data() {
        assert!(matches!(
            decode(&[0x03], 2, 1, 8),
            Err(Error::Corrupt("bmp: truncated RLE data"))
        ));
    }

    #[test]
    fn truncated_absolute_run_is_truncated_rle_data() {
        assert!(matches!(
            decode(&[0x00, 0x03, 0x01], 3, 1, 8),
            Err(Error::Corrupt("bmp: truncated RLE data"))
        ));
    }

    #[test]
    fn missing_pad_byte_is_truncated_rle_data() {
        assert!(matches!(
            decode(&[0x00, 0x03, 0x01, 0x02, 0x03], 3, 1, 8),
            Err(Error::Corrupt("bmp: truncated RLE data"))
        ));
    }

    #[test]
    fn index_beyond_palette_is_out_of_range() {
        assert!(matches!(
            decode(&[0x01, 0x09], 1, 1, 8),
            Err(Error::Corrupt("bmp: palette index out of range"))
        ));
    }

    #[test]
    fn end_of_input_after_last_row_is_accepted() {
        let rgba = decode(&[0x01, 0x01], 1, 1, 8).expect("decode");
        assert_eq!(pixel(&rgba, 1, 0, 0), [4, 5, 6, 255]);
    }

    #[test]
    fn end_of_input_mid_row_is_truncated() {
        assert!(matches!(
            decode(&[0x01, 0x01], 2, 1, 8),
            Err(Error::Corrupt("bmp: truncated RLE data"))
        ));
    }

    #[test]
    fn delta_clamped_to_canvas() {
        let rgba = decode(&[0x00, 0x02, 0xFF, 0xFF], 2, 2, 8).expect("decode");
        for y in 0..2 {
            for x in 0..2 {
                assert_eq!(pixel(&rgba, 2, x, y), BLACK);
            }
        }
    }
}
