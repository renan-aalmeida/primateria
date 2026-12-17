//! Test-only fixture regeneration. Run with:
//!
//! ```text
//! cargo test -p primateria-format-gif --lib -- --ignored regenerate_fixtures
//! ```
//!
//! This is the only place in the crate that touches the filesystem. The LZW
//! writer here is deliberately independent of `crate::lzw`.

use std::collections::HashMap;
use std::path::PathBuf;

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

struct BitWriter {
    bytes: Vec<u8>,
    acc: u64,
    bits: u8,
}

impl BitWriter {
    fn new() -> Self {
        BitWriter {
            bytes: Vec::new(),
            acc: 0,
            bits: 0,
        }
    }

    fn write(&mut self, code: u16, width: u8) {
        self.acc |= u64::from(code) << self.bits;
        self.bits += width;
        while self.bits >= 8 {
            self.bytes.push(self.acc as u8);
            self.acc >>= 8;
            self.bits -= 8;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.bytes.push(self.acc as u8);
        }
        self.bytes
    }
}

fn lzw_compress(indices: &[u8], min_code_size: u8) -> Vec<u8> {
    let min = min_code_size.clamp(2, 8);
    let clear = 1u16 << min;
    let eoi = clear + 1;
    let mut width = min + 1;
    let mut next = clear + 2;
    let mut dictionary: HashMap<(u16, u8), u16> = HashMap::new();
    let mut writer = BitWriter::new();
    writer.write(clear, width);

    let Some((&first, rest)) = indices.split_first() else {
        writer.write(eoi, width);
        return writer.finish();
    };

    let mut current = u16::from(first);
    for &byte in rest {
        if let Some(&code) = dictionary.get(&(current, byte)) {
            current = code;
            continue;
        }
        writer.write(current, width);
        if next < 4096 {
            dictionary.insert((current, byte), next);
            next += 1;
            if next == (1u16 << width) + 1 && width < 12 {
                width += 1;
            }
        } else {
            writer.write(clear, width);
            dictionary.clear();
            next = clear + 2;
            width = min + 1;
        }
        current = u16::from(byte);
    }

    writer.write(current, width);
    // The decoder inserts one entry for the final code before reading EOI.
    if next == (1u16 << width) && width < 12 {
        width += 1;
    }
    writer.write(eoi, width);
    writer.finish()
}

fn sub_blocks(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in data.chunks(255) {
        out.push(chunk.len() as u8);
        out.extend_from_slice(chunk);
    }
    out.push(0);
    out
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn descriptor(out: &mut Vec<u8>, left: u16, top: u16, width: u16, height: u16, packed: u8) {
    out.push(0x2C);
    push_u16(out, left);
    push_u16(out, top);
    push_u16(out, width);
    push_u16(out, height);
    out.push(packed);
}

fn write_fixture(name: &str, bytes: &[u8]) {
    let path = fixtures_dir().join(name);
    std::fs::write(&path, bytes).expect("write fixture");
    assert!(
        image::load_from_memory(bytes).is_ok(),
        "{name} must decode with image"
    );
}

#[test]
#[ignore]
fn regenerate_fixtures() {
    std::fs::create_dir_all(fixtures_dir()).expect("create fixtures dir");

    // GIF87a, global table, full frame, no GCE.
    let mut out = Vec::new();
    out.extend_from_slice(b"GIF87a");
    push_u16(&mut out, 8);
    push_u16(&mut out, 6);
    out.extend_from_slice(&[0x81, 0, 0]);
    for entry in [[0, 0, 0], [255, 0, 0], [0, 255, 0], [0, 0, 255]] {
        out.extend_from_slice(&entry);
    }
    descriptor(&mut out, 0, 0, 8, 6, 0x00);
    out.push(2);
    let indices: Vec<u8> = (0..48)
        .map(|index| {
            let x = index % 8;
            let y = index / 8;
            ((x + y) % 4) as u8
        })
        .collect();
    out.extend_from_slice(&sub_blocks(&lzw_compress(&indices, 2)));
    out.push(0x3B);
    write_fixture("gif87a-static.gif", &out);

    // GIF89a with GCE transparency.
    let mut out = Vec::new();
    out.extend_from_slice(b"GIF89a");
    push_u16(&mut out, 8);
    push_u16(&mut out, 6);
    out.extend_from_slice(&[0x81, 0, 0]);
    for entry in [[0, 0, 0], [255, 255, 255], [0, 0, 255], [255, 0, 0]] {
        out.extend_from_slice(&entry);
    }
    out.extend_from_slice(&[0x21, 0xF9, 0x04, 0x01, 0x00, 0x00, 0x01, 0x00]);
    descriptor(&mut out, 0, 0, 8, 6, 0x00);
    out.push(2);
    let mut indices = Vec::new();
    for y in 0..6u32 {
        for x in 0..8u32 {
            let index = if (x + y) % 3 == 0 {
                1
            } else if x % 2 == 0 {
                2
            } else {
                0
            };
            indices.push(index);
        }
    }
    out.extend_from_slice(&sub_blocks(&lzw_compress(&indices, 2)));
    out.push(0x3B);
    write_fixture("gif89a-transparent.gif", &out);

    // GIF89a with the interlace flag; the stream is in pass order.
    let mut out = Vec::new();
    out.extend_from_slice(b"GIF89a");
    push_u16(&mut out, 8);
    push_u16(&mut out, 9);
    out.extend_from_slice(&[0x81, 0, 0]);
    for entry in [[0, 0, 0], [255, 0, 0], [0, 255, 0], [0, 0, 255]] {
        out.extend_from_slice(&entry);
    }
    descriptor(&mut out, 0, 0, 8, 9, 0x40);
    out.push(2);
    let mut indices = Vec::new();
    for (start, step) in [(0usize, 8usize), (4, 8), (2, 4), (1, 2)] {
        let mut row = start;
        while row < 9 {
            for _ in 0..8 {
                indices.push((row % 4) as u8);
            }
            row += step;
        }
    }
    out.extend_from_slice(&sub_blocks(&lzw_compress(&indices, 2)));
    out.push(0x3B);
    write_fixture("gif89a-interlaced.gif", &out);

    // GIF89a with a local colour table overriding the global one.
    let mut out = Vec::new();
    out.extend_from_slice(b"GIF89a");
    push_u16(&mut out, 6);
    push_u16(&mut out, 4);
    out.extend_from_slice(&[0x81, 0, 0]);
    for entry in [[1, 1, 1], [2, 2, 2], [3, 3, 3], [4, 4, 4]] {
        out.extend_from_slice(&entry);
    }
    descriptor(&mut out, 0, 0, 6, 4, 0x82);
    for index in 0..8u8 {
        out.push(index.wrapping_mul(8));
        out.push(index.wrapping_mul(16));
        out.push(index.wrapping_mul(32));
    }
    out.push(3);
    let mut indices = Vec::new();
    for _ in 0..4 {
        for x in 0..6u8 {
            indices.push(x % 8);
        }
    }
    out.extend_from_slice(&sub_blocks(&lzw_compress(&indices, 3)));
    out.push(0x3B);
    write_fixture("gif89a-local-table.gif", &out);

    // A frame smaller than the logical screen, at an offset.
    let mut out = Vec::new();
    out.extend_from_slice(b"GIF89a");
    push_u16(&mut out, 10);
    push_u16(&mut out, 8);
    out.extend_from_slice(&[0x81, 0, 0]);
    for entry in [[0, 0, 0], [255, 0, 0], [0, 255, 0], [0, 0, 255]] {
        out.extend_from_slice(&entry);
    }
    descriptor(&mut out, 3, 2, 4, 3, 0x00);
    out.push(2);
    let mut indices = Vec::new();
    for y in 0..3u32 {
        for x in 0..4u32 {
            indices.push(((x + y) % 3) as u8);
        }
    }
    out.extend_from_slice(&sub_blocks(&lzw_compress(&indices, 2)));
    out.push(0x3B);
    write_fixture("gif-subrect.gif", &out);

    // Two frames written by `image`; the first frame is the expectation.
    let mut buffer = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut buffer);
        encoder
            .encode_frames((0..2).map(|frame| {
                let mut image = image::RgbaImage::new(6, 4);
                for (x, y, pixel) in image.enumerate_pixels_mut() {
                    *pixel = if frame == 0 {
                        image::Rgba([(x * 40) as u8, (y * 50) as u8, 0, 255])
                    } else {
                        image::Rgba([0, (x * 30) as u8, (y * 60) as u8, 255])
                    };
                }
                image::Frame::from_parts(image, 0, 0, image::Delay::from_numer_denom_ms(100, 1))
            }))
            .expect("encode animated fixture");
    }
    write_fixture("gif-animated.gif", &buffer);
}
