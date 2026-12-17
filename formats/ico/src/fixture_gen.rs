//! Test-only ICO/CUR builders and fixture regeneration. Run with:
//!
//! ```text
//! cargo test -p primateria-format-ico --lib -- --ignored regenerate_fixtures
//! ```
//!
//! This is the only place in the crate that touches the filesystem. It writes
//! `ico-dib1.ico`, `ico-dib4.ico`, `ico-dib8.ico`, `ico-dib24.ico`,
//! `ico-multi.ico`, `ico-cursor.cur` and `ico-256.ico`.
//!
//! `ico-png.ico` and `ico-bmp32.ico` come from ffmpeg 6.0, run in
//! `tests/fixtures`:
//!
//! ```text
//! ffmpeg -f lavfi -i testsrc2=size=32x32 -vf format=rgba,colorchannelmixer=aa=0.5 \
//!     -frames:v 1 -c:v png -pix_fmt rgba ico-png.ico
//! ffmpeg -f lavfi -i testsrc2=size=32x32 -vf format=rgba,colorchannelmixer=aa=0.5 \
//!     -frames:v 1 -c:v bmp -pix_fmt bgra ico-bmp32.ico
//! ```

use std::path::PathBuf;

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

fn ico(entries: &[Entry<'_>]) -> Vec<u8> {
    container(1, entries)
}

/// `0xAARRGGBB` gradient whose alpha is 0 on every fifth diagonal.
fn argb(x: u32, y: u32) -> u32 {
    let alpha = if (x + y).is_multiple_of(5) {
        0
    } else {
        40 + (x * 7 + y * 3) % 216
    };
    (alpha << 24) | ((x * 255 / 47) << 16) | ((y * 255 / 47) << 8) | (x * y % 256)
}

fn palette(len: u32) -> Vec<[u8; 3]> {
    (0..len)
        .map(|i| {
            [
                (i * 37 % 256) as u8,
                (255 - i * 11 % 256) as u8,
                (i * 89 % 256) as u8,
            ]
        })
        .collect()
}

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

#[test]
#[ignore]
fn regenerate_fixtures() {
    let dir = fixtures_dir();
    let write = |name: &str, bytes: Vec<u8>| {
        std::fs::write(dir.join(name), bytes).expect("write fixture");
    };
    let clear = |x: u32, y: u32| argb(x, y) >> 24 == 0;

    // Palette depths: odd widths so XOR and mask rows both need padding.
    let one = dib(
        13,
        9,
        1,
        &palette(2),
        |x, y| (x * x + y) % 2,
        |x, y| (x + 2 * y) % 7 == 0,
    );
    write("ico-dib1.ico", ico(&[(13, 9, [1, 1], &one)]));
    let four = dib(
        11,
        7,
        4,
        &palette(16),
        |x, y| (x + 3 * y) % 16,
        |x, y| x == y,
    );
    write("ico-dib4.ico", ico(&[(11, 7, [1, 4], &four)]));
    // 37 of 256 colours: biClrUsed is set.
    let eight = dib(
        9,
        6,
        8,
        &palette(37),
        |x, y| (5 * x + 7 * y) % 37,
        |x, y| x * y % 4 == 1,
    );
    write("ico-dib8.ico", ico(&[(9, 6, [1, 8], &eight)]));
    let rgb = |x: u32, y: u32| argb(x, y) & 0x00FF_FFFF;
    let bgr = dib(7, 5, 24, &[], rgb, |x, y| x + y == 6 || x == 0);
    write("ico-dib24.ico", ico(&[(7, 5, [1, 24], &bgr)]));

    // The best entry (largest, and deepest) sits between two others.
    let small = dib(16, 16, 32, &[], argb, clear);
    let large = dib(48, 48, 32, &[], argb, clear);
    let middle = dib(32, 32, 24, &[], rgb, |x, _| x < 4);
    write(
        "ico-multi.ico",
        ico(&[
            (16, 16, [1, 32], &small),
            (48, 48, [1, 32], &large),
            (32, 32, [1, 24], &middle),
        ]),
    );

    // Hotspot (5, 9) in the planes and bit-count fields.
    let cursor = dib(24, 24, 32, &[], argb, clear);
    write("ico-cursor.cur", container(2, &[(24, 24, [5, 9], &cursor)]));

    // 256x256 is stored as 0x0 in the directory.
    let big = dib(
        256,
        256,
        4,
        &palette(16),
        |x, y| (x / 16 + y / 16) % 16,
        |x, y| {
            let (dx, dy) = (x.abs_diff(128), y.abs_diff(128));
            dx * dx + dy * dy > 120 * 120
        },
    );
    write("ico-256.ico", ico(&[(0, 0, [1, 4], &big)]));
}
