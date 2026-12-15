//! Test-only ICO/CUR builders.

/// A `BITMAPINFOHEADER` DIB as stored in an ICO: height doubled, palette,
/// bottom-up XOR rows of `pixel(x, y)` and an AND mask of `transparent(x, y)`,
/// rows padded to 4 bytes.
///
/// `pixel` is a palette index below 24 bpp, `0xRRGGBB` at 24 and `0xAARRGGBB`
/// at 32. `biClrUsed` is 0 when the palette is full, else its length.
pub(crate) fn dib(
    width: u32,
    height: u32,
    bit_count: u16,
    palette: &[[u8; 3]],
    pixel: impl Fn(u32, u32) -> u32,
    transparent: impl Fn(u32, u32) -> bool,
) -> Vec<u8> {
    let bits = u32::from(bit_count);
    let colors_used = if palette.len() == 1 << bits {
        0
    } else {
        palette.len() as u32
    };
    let xor_stride = (width * bits).div_ceil(32) * 4;
    let mask_stride = width.div_ceil(32) * 4;
    let mut out = Vec::new();
    for field in [40, width, height * 2] {
        out.extend_from_slice(&field.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&bit_count.to_le_bytes());
    let image_size = (xor_stride + mask_stride) * height;
    for field in [0, image_size, 0, 0, colors_used, 0] {
        out.extend_from_slice(&field.to_le_bytes());
    }
    for [r, g, b] in palette {
        out.extend_from_slice(&[*b, *g, *r, 0]);
    }
    for y in (0..height).rev() {
        let mut row = vec![0u8; xor_stride as usize];
        for x in 0..width {
            let value = pixel(x, y);
            match bit_count {
                24 => row[x as usize * 3..][..3].copy_from_slice(&value.to_le_bytes()[..3]),
                32 => row[x as usize * 4..][..4].copy_from_slice(&value.to_le_bytes()),
                _ => {
                    let bit = x * bits;
                    row[(bit / 8) as usize] |= (value << (8 - bits - bit % 8)) as u8;
                }
            }
        }
        out.extend_from_slice(&row);
    }
    for y in (0..height).rev() {
        let mut row = vec![0u8; mask_stride as usize];
        for x in (0..width).filter(|&x| transparent(x, y)) {
            row[(x / 8) as usize] |= 0x80 >> (x % 8);
        }
        out.extend_from_slice(&row);
    }
    out
}

/// One directory entry: width and height bytes (0 means 256), the two 16-bit
/// fields (planes and bit count for an icon, hotspot x and y for a cursor),
/// and the payload.
pub(crate) type Entry<'a> = (u8, u8, [u16; 2], &'a [u8]);

/// An `ICONDIR` of `kind` (1 icon, 2 cursor), its entries, then the payloads
/// in entry order.
pub(crate) fn container(kind: u16, entries: &[Entry<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    for field in [0, kind, entries.len() as u16] {
        out.extend_from_slice(&field.to_le_bytes());
    }
    let mut offset = 6 + 16 * entries.len();
    for (width, height, fields, payload) in entries {
        out.extend_from_slice(&[*width, *height, 0, 0]);
        for field in fields {
            out.extend_from_slice(&field.to_le_bytes());
        }
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += payload.len();
    }
    for (_, _, _, payload) in entries {
        out.extend_from_slice(payload);
    }
    out
}
