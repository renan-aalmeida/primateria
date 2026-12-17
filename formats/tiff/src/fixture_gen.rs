//! Test-only fixture regeneration. Run with:
//!
//! ```text
//! cargo test -p primateria-format-tiff --lib -- --ignored regenerate_fixtures
//! ```
//!
//! This is the only place in the crate that touches the filesystem. The pixel
//! content and the container layout are pinned so the committed fixture sizes
//! are reproducible.
//!
//! The fixtures that come from ffmpeg (`testsrc2`, ffmpeg 6.0 on PATH) are
//! rebuilt separately:
//!
//! ```text
//! cargo test -p primateria-format-tiff --lib -- --ignored regenerate_ffmpeg_fixtures
//! ```

use std::path::PathBuf;

use crate::header::ByteOrder;
use crate::tags::{
    BITS_PER_SAMPLE, COLOR_MAP, COMPRESSION, EXTRA_SAMPLES, IMAGE_LENGTH, IMAGE_WIDTH, PHOTOMETRIC,
    PLANAR_CONFIGURATION, PREDICTOR, REFERENCE_BLACK_WHITE, ROWS_PER_STRIP, SAMPLES_PER_PIXEL,
    STRIP_BYTE_COUNTS, STRIP_OFFSETS, TILE_BYTE_COUNTS, TILE_LENGTH, TILE_OFFSETS, TILE_WIDTH,
    TYPE_LONG, TYPE_RATIONAL, TYPE_SHORT, YCBCR_COEFFICIENTS, YCBCR_SUBSAMPLING,
};

pub(crate) fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

pub(crate) fn rgb_gradient(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            data.push((x * 255 / (width - 1)) as u8);
            data.push((y * 255 / (height - 1)) as u8);
            data.push(((x + y) * 255 / (width + height - 2)) as u8);
        }
    }
    data
}

pub(crate) fn rgba_gradient(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            data.push((x * 255 / (width - 1)) as u8);
            data.push((y * 255 / (height - 1)) as u8);
            data.push(((x + y) * 255 / (width + height - 2)) as u8);
            data.push(((x * 7 + y * 3) % 256) as u8);
        }
    }
    data
}

pub(crate) fn gray_ramp(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            data.push((((x * 255 / (width - 1)) + (y * 255 / (height - 1))) / 2) as u8);
        }
    }
    data
}

/// Three samples per pixel with distinct high and low bytes, so 16-bit decoding
/// exercises both byte orders and the 16-to-8 rounding.
pub(crate) fn rgb16_pattern(width: u32, height: u32) -> Vec<u16> {
    let mut data = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            for channel in 0..3 {
                data.push(((x * 9029 + y * 3361 + channel * 21011) * 7 % 65536) as u16);
            }
        }
    }
    data
}

pub(crate) fn words(order: ByteOrder, values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| match order {
            ByteOrder::Little => value.to_le_bytes(),
            ByteOrder::Big => value.to_be_bytes(),
        })
        .collect()
}

/// MSB-first, one code per input byte, early change identical to the decoder.
pub(crate) fn lzw_literal_encode(input: &[u8]) -> Vec<u8> {
    let mut writer = BitWriter::new();
    writer.write(256, 9);
    let mut width = 9u8;
    let mut next_code = 258u32;
    let mut seen = false;
    for &byte in input {
        writer.write(u16::from(byte), width);
        if seen {
            next_code += 1;
            if next_code == (1 << width) - 1 && width < 12 {
                width += 1;
            }
        }
        seen = true;
    }
    writer.write(257, width);
    writer.finish()
}

pub(crate) fn packbits_encode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut position = 0usize;
    while position < input.len() {
        let value = input[position];
        let mut run = 1usize;
        while position + run < input.len() && input[position + run] == value && run < 128 {
            run += 1;
        }
        if run >= 3 {
            out.push((257 - run) as u8);
            out.push(value);
            position += run;
        } else {
            let start = position;
            let mut end = position;
            while end < input.len() && end - start < 128 {
                let mut lookahead = 1usize;
                while end + lookahead < input.len()
                    && input[end + lookahead] == input[end]
                    && lookahead < 3
                {
                    lookahead += 1;
                }
                if lookahead >= 3 {
                    break;
                }
                end += 1;
            }
            out.push((end - start - 1) as u8);
            out.extend_from_slice(&input[start..end]);
            position = end;
        }
    }
    out
}

pub(crate) struct Tag {
    pub tag: u16,
    pub field_type: u16,
    pub values: Vec<u32>,
}

impl Tag {
    pub(crate) fn short(tag: u16, values: &[u32]) -> Self {
        Tag {
            tag,
            field_type: TYPE_SHORT,
            values: values.to_vec(),
        }
    }

    pub(crate) fn long(tag: u16, values: &[u32]) -> Self {
        Tag {
            tag,
            field_type: TYPE_LONG,
            values: values.to_vec(),
        }
    }

    /// `values` holds numerator, denominator pairs.
    pub(crate) fn rational(tag: u16, pairs: &[(u32, u32)]) -> Self {
        Tag {
            tag,
            field_type: TYPE_RATIONAL,
            values: pairs.iter().flat_map(|&(num, den)| [num, den]).collect(),
        }
    }

    fn type_size(&self) -> usize {
        crate::tags::type_size(self.field_type).unwrap_or(1) as usize
    }

    fn byte_len(&self) -> usize {
        count(self.field_type, &self.values) * self.type_size()
    }
}

fn count(field_type: u16, values: &[u32]) -> usize {
    if field_type == TYPE_RATIONAL {
        values.len() / 2
    } else {
        values.len()
    }
}

fn push_u16(out: &mut Vec<u8>, order: ByteOrder, value: u16) {
    out.extend_from_slice(&match order {
        ByteOrder::Little => value.to_le_bytes(),
        ByteOrder::Big => value.to_be_bytes(),
    });
}

fn push_u32(out: &mut Vec<u8>, order: ByteOrder, value: u32) {
    out.extend_from_slice(&match order {
        ByteOrder::Little => value.to_le_bytes(),
        ByteOrder::Big => value.to_be_bytes(),
    });
}

fn encode_values(out: &mut Vec<u8>, order: ByteOrder, field_type: u16, values: &[u32]) {
    for &value in values {
        match field_type {
            TYPE_SHORT => push_u16(out, order, value as u16),
            TYPE_LONG | TYPE_RATIONAL => push_u32(out, order, value),
            _ => {}
        }
    }
}

fn resolved_values(tag: &Tag, strips: &[Vec<u8>], strip_offsets: &[u32]) -> Vec<u32> {
    match tag.tag {
        STRIP_OFFSETS | TILE_OFFSETS => strip_offsets.to_vec(),
        STRIP_BYTE_COUNTS | TILE_BYTE_COUNTS => {
            strips.iter().map(|strip| strip.len() as u32).collect()
        }
        _ => tag.values.clone(),
    }
}

/// Lays an IFD at `ifd_offset`: header gap is the caller's job. Out-of-line
/// tag blocks follow in ascending tag order, then the strips back to back.
pub(crate) fn build_ifd(
    order: ByteOrder,
    tags: &[Tag],
    strips: &[Vec<u8>],
    ifd_offset: u32,
    next_ifd: u32,
) -> Vec<u8> {
    let ifd_size = 2 + tags.len() * 12 + 4;
    let mut cursor = ifd_offset + ifd_size as u32;
    let mut block_offsets = vec![None; tags.len()];
    let mut ascending: Vec<usize> = (0..tags.len()).collect();
    ascending.sort_by_key(|&index| tags[index].tag);
    for &index in &ascending {
        if tags[index].byte_len() > 4 {
            block_offsets[index] = Some(cursor);
            cursor += tags[index].byte_len() as u32;
        }
    }
    let strips_base = cursor;

    let mut strip_offsets = Vec::with_capacity(strips.len());
    let mut strip_cursor = strips_base;
    for strip in strips {
        strip_offsets.push(strip_cursor);
        strip_cursor += strip.len() as u32;
    }

    let mut out = Vec::new();
    push_u16(&mut out, order, tags.len() as u16);
    for (index, tag) in tags.iter().enumerate() {
        let values = resolved_values(tag, strips, &strip_offsets);
        let mut data = Vec::new();
        encode_values(&mut data, order, tag.field_type, &values);
        push_u16(&mut out, order, tag.tag);
        push_u16(&mut out, order, tag.field_type);
        push_u32(&mut out, order, count(tag.field_type, &values) as u32);
        let mut value_field = [0u8; 4];
        if data.len() <= 4 {
            if let Some(target) = value_field.get_mut(..data.len()) {
                target.copy_from_slice(&data);
            }
        } else if let Some(offset) = block_offsets[index] {
            value_field = match order {
                ByteOrder::Little => offset.to_le_bytes(),
                ByteOrder::Big => offset.to_be_bytes(),
            };
        }
        out.extend_from_slice(&value_field);
    }
    push_u32(&mut out, order, next_ifd);
    for &index in &ascending {
        if block_offsets[index].is_some() {
            let tag = &tags[index];
            let values = resolved_values(tag, strips, &strip_offsets);
            encode_values(&mut out, order, tag.field_type, &values);
        }
    }
    for strip in strips {
        out.extend_from_slice(strip);
    }
    debug_assert_eq!(out.len() as u32, strip_cursor - ifd_offset);
    out
}

pub(crate) fn build_tiff(order: ByteOrder, tags: &[Tag], strips: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    match order {
        ByteOrder::Little => out.extend_from_slice(b"II"),
        ByteOrder::Big => out.extend_from_slice(b"MM"),
    }
    push_u16(&mut out, order, 42);
    push_u32(&mut out, order, 8);
    out.extend(build_ifd(order, tags, strips, 8, 0));
    out
}

pub(crate) fn compress(compression: u32, data: &[u8]) -> Vec<u8> {
    match compression {
        5 => lzw_literal_encode(data),
        8 | 32946 => miniz_oxide::deflate::compress_to_vec_zlib(data, 6),
        32773 => packbits_encode(data),
        _ => data.to_vec(),
    }
}

/// Interleaved sample values (8-bit values unless `sixteen_bit`) plus the
/// container options `raster_tiff` lays them out with.
pub(crate) struct Raster<'a> {
    pub width: u32,
    pub height: u32,
    pub samples: u32,
    pub photometric: u32,
    pub values: &'a [u16],
    pub sixteen_bit: bool,
    pub order: ByteOrder,
    pub compression: u32,
    pub predictor: bool,
    pub rows_per_strip: u32,
    /// TileWidth and TileLength; `None` writes strips of `rows_per_strip`.
    pub tile: Option<(u32, u32)>,
    /// PlanarConfiguration 2: every chunk of sample 0, then of sample 1, ...
    pub planar: bool,
}

/// One row of samples, horizontally differenced when the raster asks for it,
/// in the raster's sample width and byte order.
fn encode_row(raster: &Raster, mut row: Vec<u16>, stride: usize) -> Vec<u8> {
    let mask = if raster.sixteen_bit { 0xffff } else { 0x00ff };
    if raster.predictor {
        for index in (stride..row.len()).rev() {
            row[index] = row[index].wrapping_sub(row[index - stride]) & mask;
        }
    }
    if raster.sixteen_bit {
        words(raster.order, &row)
    } else {
        row.iter().map(|&value| value as u8).collect()
    }
}

pub(crate) fn raster_tiff(raster: &Raster) -> Vec<u8> {
    let samples = raster.samples as usize;
    let (chunk_width, chunk_height) = raster.tile.unwrap_or((raster.width, raster.rows_per_strip));
    // Samples past the right or bottom edge pad a tile with zeros.
    let sample = |x: u32, y: u32, index: usize| -> u16 {
        if x < raster.width && y < raster.height {
            raster.values[(y * raster.width + x) as usize * samples + index]
        } else {
            0
        }
    };
    let planes: Vec<Vec<usize>> = if raster.planar {
        (0..samples).map(|index| vec![index]).collect()
    } else {
        vec![(0..samples).collect()]
    };
    let mut chunks = Vec::new();
    for plane in &planes {
        for y0 in (0..raster.height).step_by(chunk_height as usize) {
            for x0 in (0..raster.width).step_by(chunk_width as usize) {
                let rows = match raster.tile {
                    Some(_) => chunk_height,
                    None => chunk_height.min(raster.height - y0),
                };
                let mut data = Vec::new();
                for y in y0..y0 + rows {
                    let row = (x0..x0 + chunk_width)
                        .flat_map(|x| plane.iter().map(move |&index| sample(x, y, index)))
                        .collect();
                    data.extend(encode_row(raster, row, plane.len()));
                }
                chunks.push(compress(raster.compression, &data));
            }
        }
    }
    let bits = if raster.sixteen_bit { 16 } else { 8 };
    let mut tags = vec![
        Tag::short(IMAGE_WIDTH, &[raster.width]),
        Tag::short(IMAGE_LENGTH, &[raster.height]),
        Tag::short(BITS_PER_SAMPLE, &vec![bits; samples]),
        Tag::short(COMPRESSION, &[raster.compression]),
        Tag::short(PHOTOMETRIC, &[raster.photometric]),
        Tag::short(SAMPLES_PER_PIXEL, &[raster.samples]),
        Tag::short(PLANAR_CONFIGURATION, &[if raster.planar { 2 } else { 1 }]),
    ];
    let placeholders = vec![0; chunks.len()];
    if raster.tile.is_some() {
        tags.push(Tag::short(TILE_WIDTH, &[chunk_width]));
        tags.push(Tag::short(TILE_LENGTH, &[chunk_height]));
        tags.push(Tag::long(TILE_OFFSETS, &placeholders));
        tags.push(Tag::long(TILE_BYTE_COUNTS, &placeholders));
    } else {
        tags.push(Tag::long(STRIP_OFFSETS, &placeholders));
        tags.push(Tag::short(ROWS_PER_STRIP, &[raster.rows_per_strip]));
        tags.push(Tag::long(STRIP_BYTE_COUNTS, &placeholders));
    }
    if raster.predictor {
        tags.push(Tag::short(PREDICTOR, &[2]));
    }
    if samples == 4 {
        tags.push(Tag::short(EXTRA_SAMPLES, &[2]));
    }
    tags.sort_by_key(|tag| tag.tag);
    build_tiff(raster.order, &tags, &chunks)
}

/// Subsampled YCbCr data units (Y in raster order, then Cb and Cr) over a
/// smooth pattern: Y from 16 to 236, Cb and Cr sweeping across 64..=192.
pub(crate) fn ycbcr_units(width: u32, height: u32, horizontal: u32, vertical: u32) -> Vec<u8> {
    let mut data = Vec::new();
    for block_y in 0..height / vertical {
        for block_x in 0..width / horizontal {
            for j in 0..vertical {
                for i in 0..horizontal {
                    let (x, y) = (block_x * horizontal + i, block_y * vertical + j);
                    data.push((16 + x * 200 / width + y * 20 / height) as u8);
                }
            }
            data.push((64 + block_x * horizontal * 128 / width) as u8);
            data.push((192 - block_y * vertical * 128 / height) as u8);
        }
    }
    data
}

/// One-strip YCbCr TIFF from `ycbcr_units`; `extra` adds the YCbCr tags.
fn ycbcr_tiff(
    width: u32,
    height: u32,
    units: Vec<u8>,
    compression: u32,
    extra: Vec<Tag>,
) -> Vec<u8> {
    let mut tags = vec![
        Tag::short(IMAGE_WIDTH, &[width]),
        Tag::short(IMAGE_LENGTH, &[height]),
        Tag::short(BITS_PER_SAMPLE, &[8, 8, 8]),
        Tag::short(COMPRESSION, &[compression]),
        Tag::short(PHOTOMETRIC, &[6]),
        Tag::long(STRIP_OFFSETS, &[0]),
        Tag::short(SAMPLES_PER_PIXEL, &[3]),
        Tag::short(ROWS_PER_STRIP, &[height]),
        Tag::long(STRIP_BYTE_COUNTS, &[0]),
        Tag::short(PLANAR_CONFIGURATION, &[1]),
    ];
    tags.extend(extra);
    tags.sort_by_key(|tag| tag.tag);
    build_tiff(ByteOrder::Little, &tags, &[compress(compression, &units)])
}

/// No YCbCr tags at all: 2x2, CCIR 601-1 coefficients, full-range codes.
fn ycbcr_defaults_fixture(extra: Vec<Tag>) -> Vec<u8> {
    ycbcr_tiff(16, 12, ycbcr_units(16, 12, 2, 2), 5, extra)
}

/// ITU-R BT.709 coefficients, 2x1, explicit full-range ReferenceBlackWhite.
fn ycbcr_bt709_fixture() -> Vec<u8> {
    let extra = vec![
        Tag::rational(
            YCBCR_COEFFICIENTS,
            &[(2126, 10000), (7152, 10000), (722, 10000)],
        ),
        Tag::short(YCBCR_SUBSAMPLING, &[2, 1]),
        Tag::rational(
            REFERENCE_BLACK_WHITE,
            &[(0, 1), (255, 1), (128, 1), (255, 1), (128, 1), (255, 1)],
        ),
    ];
    ycbcr_tiff(16, 12, ycbcr_units(16, 12, 2, 1), 8, extra)
}

fn rgb_tags(width: u32, height: u32, rows_per_strip: u32, strip_count: usize) -> Vec<Tag> {
    vec![
        Tag::short(IMAGE_WIDTH, &[width]),
        Tag::short(IMAGE_LENGTH, &[height]),
        Tag::short(BITS_PER_SAMPLE, &[8, 8, 8]),
        Tag::short(COMPRESSION, &[1]),
        Tag::short(PHOTOMETRIC, &[2]),
        Tag::long(STRIP_OFFSETS, &vec![0; strip_count]),
        Tag::short(SAMPLES_PER_PIXEL, &[3]),
        Tag::short(ROWS_PER_STRIP, &[rows_per_strip]),
        Tag::long(STRIP_BYTE_COUNTS, &vec![0; strip_count]),
        Tag::short(PLANAR_CONFIGURATION, &[1]),
    ]
}

#[test]
#[ignore]
fn regenerate_fixtures() {
    let dir = fixtures_dir();
    std::fs::create_dir_all(&dir).expect("create fixtures dir");

    let write = |name: &str, bytes: &[u8], expected: usize| {
        assert_eq!(bytes.len(), expected, "{name}: fixture length");
        std::fs::write(dir.join(name), bytes).expect("write fixture");
    };

    // 1: uncompressed RGB, three strips.
    let pixels = rgb_gradient(8, 6);
    let strips: Vec<Vec<u8>> = pixels.chunks(2 * 8 * 3).map(<[u8]>::to_vec).collect();
    let tags = rgb_tags(8, 6, 2, strips.len());
    write(
        "tiff-rgb8-none.tif",
        &build_tiff(ByteOrder::Little, &tags, &strips),
        308,
    );

    // 2: unassociated alpha, one strip.
    let pixels = rgba_gradient(8, 6);
    let mut tags = rgb_tags(8, 6, 6, 1);
    for tag in &mut tags {
        if tag.tag == BITS_PER_SAMPLE {
            tag.values = vec![8, 8, 8, 8];
        } else if tag.tag == SAMPLES_PER_PIXEL {
            tag.values = vec![4];
        }
    }
    tags.push(Tag::short(EXTRA_SAMPLES, &[2]));
    write(
        "tiff-rgba8-none.tif",
        &build_tiff(ByteOrder::Little, &tags, &[pixels]),
        346,
    );

    // 3 and 4: BlackIsZero and WhiteIsZero gray.
    for (name, photometric) in [
        ("tiff-gray8-none.tif", 1u32),
        ("tiff-gray8-white-is-zero.tif", 0u32),
    ] {
        let pixels = gray_ramp(8, 6);
        let tags = vec![
            Tag::short(IMAGE_WIDTH, &[8]),
            Tag::short(IMAGE_LENGTH, &[6]),
            Tag::short(BITS_PER_SAMPLE, &[8]),
            Tag::short(COMPRESSION, &[1]),
            Tag::short(PHOTOMETRIC, &[photometric]),
            Tag::long(STRIP_OFFSETS, &[0]),
            Tag::short(SAMPLES_PER_PIXEL, &[1]),
            Tag::short(ROWS_PER_STRIP, &[6]),
            Tag::long(STRIP_BYTE_COUNTS, &[0]),
            Tag::short(PLANAR_CONFIGURATION, &[1]),
        ];
        write(name, &build_tiff(ByteOrder::Little, &tags, &[pixels]), 182);
    }

    // 5: palette; the ColorMap is the only out-of-line tag.
    let mut pixels = Vec::with_capacity(8 * 6);
    for y in 0..6u32 {
        for x in 0..8u32 {
            pixels.push(((x * 17 + y * 31) % 256) as u8);
        }
    }
    let mut colormap = Vec::with_capacity(768);
    for _channel in 0..3 {
        for index in 0..256u32 {
            colormap.push((index << 8) | (255 - index));
        }
    }
    let tags = vec![
        Tag::short(IMAGE_WIDTH, &[8]),
        Tag::short(IMAGE_LENGTH, &[6]),
        Tag::short(BITS_PER_SAMPLE, &[8]),
        Tag::short(COMPRESSION, &[1]),
        Tag::short(PHOTOMETRIC, &[3]),
        Tag::long(STRIP_OFFSETS, &[0]),
        Tag::short(SAMPLES_PER_PIXEL, &[1]),
        Tag::short(ROWS_PER_STRIP, &[6]),
        Tag::long(STRIP_BYTE_COUNTS, &[0]),
        Tag::short(COLOR_MAP, &colormap),
    ];
    write(
        "tiff-palette8-none.tif",
        &build_tiff(ByteOrder::Little, &tags, &[pixels]),
        1718,
    );

    // 6: gray plus alpha with an inline four-byte BitsPerSample array.
    let mut pixels = Vec::with_capacity(8 * 6 * 2);
    for y in 0..6u32 {
        for x in 0..8u32 {
            pixels.push((((x * 255 / 7) + (y * 255 / 5)) / 2) as u8);
            pixels.push(((x * 13 + y * 29) % 256) as u8);
        }
    }
    let tags = vec![
        Tag::short(IMAGE_WIDTH, &[8]),
        Tag::short(IMAGE_LENGTH, &[6]),
        Tag::short(BITS_PER_SAMPLE, &[8, 8]),
        Tag::short(COMPRESSION, &[1]),
        Tag::short(PHOTOMETRIC, &[1]),
        Tag::long(STRIP_OFFSETS, &[0]),
        Tag::short(SAMPLES_PER_PIXEL, &[2]),
        Tag::short(ROWS_PER_STRIP, &[6]),
        Tag::long(STRIP_BYTE_COUNTS, &[0]),
        Tag::short(PLANAR_CONFIGURATION, &[1]),
    ];
    write(
        "tiff-gray8-alpha.tif",
        &build_tiff(ByteOrder::Little, &tags, &[pixels]),
        230,
    );

    // 7: LZW over a 40x20 gradient (2400 bytes) so code widths cross
    // 10->11 and 11->12.
    let pixels = rgb_gradient(40, 20);
    let strip = lzw_literal_encode(&pixels);
    assert_eq!(strip.len(), 3252);
    let mut tags = rgb_tags(40, 20, 20, 1);
    for tag in &mut tags {
        if tag.tag == COMPRESSION {
            tag.values = vec![5];
        }
    }
    write(
        "tiff-rgb8-lzw.tif",
        &build_tiff(ByteOrder::Little, &tags, &[strip]),
        3392,
    );

    // 8: PackBits, replicate then literal.
    let mut pixels = vec![0x40u8; 72];
    pixels.extend((0..72u8).collect::<Vec<u8>>());
    let strip = packbits_encode(&pixels);
    assert_eq!(strip, {
        let mut expected = vec![185u8, 0x40, 71];
        expected.extend(0..72u8);
        expected
    });
    let mut tags = rgb_tags(8, 6, 6, 1);
    for tag in &mut tags {
        if tag.tag == COMPRESSION {
            tag.values = vec![32773];
        }
    }
    write(
        "tiff-rgb8-packbits.tif",
        &build_tiff(ByteOrder::Little, &tags, &[strip]),
        215,
    );

    // 9: Deflate; the total is 140 + the compressor's strip length.
    let pixels = rgb_gradient(8, 6);
    let strip = miniz_oxide::deflate::compress_to_vec_zlib(&pixels, 6);
    let mut tags = rgb_tags(8, 6, 6, 1);
    for tag in &mut tags {
        if tag.tag == COMPRESSION {
            tag.values = vec![8];
        }
    }
    let bytes = build_tiff(ByteOrder::Little, &tags, std::slice::from_ref(&strip));
    write("tiff-rgb8-deflate.tif", &bytes, 140 + strip.len());

    // 10: big-endian, one strip.
    let pixels = rgb_gradient(8, 6);
    let tags = rgb_tags(8, 6, 6, 1);
    write(
        "tiff-rgb8-big-endian.tif",
        &build_tiff(ByteOrder::Big, &tags, &[pixels]),
        284,
    );

    // 11: two pages; the first page is 284 bytes and page two follows at 284.
    let page_one = build_tiff(
        ByteOrder::Little,
        &rgb_tags(8, 6, 6, 1),
        &[rgb_gradient(8, 6)],
    );
    assert_eq!(page_one.len(), 284);
    let mut multipage = page_one;
    multipage[130..134].copy_from_slice(&284u32.to_le_bytes());
    let page_two_tags = vec![
        Tag::short(IMAGE_WIDTH, &[2]),
        Tag::short(IMAGE_LENGTH, &[2]),
        Tag::short(BITS_PER_SAMPLE, &[8]),
        Tag::short(COMPRESSION, &[1]),
        Tag::short(PHOTOMETRIC, &[1]),
        Tag::long(STRIP_OFFSETS, &[0]),
        Tag::short(SAMPLES_PER_PIXEL, &[1]),
        Tag::short(ROWS_PER_STRIP, &[2]),
        Tag::long(STRIP_BYTE_COUNTS, &[0]),
        Tag::short(PLANAR_CONFIGURATION, &[1]),
    ];
    multipage.extend(build_ifd(
        ByteOrder::Little,
        &page_two_tags,
        &[vec![1, 2, 3, 4]],
        284,
        0,
    ));
    write("tiff-multipage.tif", &multipage, 414);

    // 12: BigTIFF header only; probing matches, decoding is unsupported.
    let mut bigtiff = b"II".to_vec();
    bigtiff.extend_from_slice(&43u16.to_le_bytes());
    bigtiff.extend_from_slice(&8u16.to_le_bytes());
    bigtiff.extend_from_slice(&0u16.to_le_bytes());
    bigtiff.extend_from_slice(&16u64.to_le_bytes());
    write("tiff-bigtiff.tif", &bigtiff, 16);

    // 13: big-endian 16-bit RGB in two strips.
    let mut tags = rgb_tags(8, 6, 3, 2);
    set_values(&mut tags, BITS_PER_SAMPLE, &[16, 16, 16]);
    let strips: Vec<Vec<u8>> = rgb16_pattern(8, 6)
        .chunks(3 * 8 * 3)
        .map(|rows| words(ByteOrder::Big, rows))
        .collect();
    write(
        "tiff-rgb16-big-endian.tif",
        &build_tiff(ByteOrder::Big, &tags, &strips),
        444,
    );

    // 14: big-endian 16-bit WhiteIsZero gray.
    let gray: Vec<u16> = rgb16_pattern(8, 6).into_iter().step_by(3).collect();
    let tags = vec![
        Tag::short(IMAGE_WIDTH, &[8]),
        Tag::short(IMAGE_LENGTH, &[6]),
        Tag::short(BITS_PER_SAMPLE, &[16]),
        Tag::short(COMPRESSION, &[1]),
        Tag::short(PHOTOMETRIC, &[0]),
        Tag::long(STRIP_OFFSETS, &[0]),
        Tag::short(SAMPLES_PER_PIXEL, &[1]),
        Tag::short(ROWS_PER_STRIP, &[6]),
        Tag::long(STRIP_BYTE_COUNTS, &[0]),
        Tag::short(PLANAR_CONFIGURATION, &[1]),
    ];
    write(
        "tiff-gray16-white-is-zero-be.tif",
        &build_tiff(ByteOrder::Big, &tags, &[words(ByteOrder::Big, &gray)]),
        230,
    );

    // 15-22: Predictor 2 over three strips, 8- and 16-bit, every compression.
    let rgb8: Vec<u16> = rgb_gradient(16, 12).into_iter().map(u16::from).collect();
    let rgb16 = rgb16_pattern(16, 12);
    for (name, sixteen_bit, order, compression, expected) in [
        (
            "tiff-rgb8-predictor-none.tif",
            false,
            ByteOrder::Little,
            1,
            752,
        ),
        (
            "tiff-rgb8-predictor-lzw.tif",
            false,
            ByteOrder::Little,
            5,
            833,
        ),
        (
            "tiff-rgb8-predictor-deflate.tif",
            false,
            ByteOrder::Little,
            8,
            340,
        ),
        (
            "tiff-rgb8-predictor-packbits.tif",
            false,
            ByteOrder::Little,
            32773,
            757,
        ),
        (
            "tiff-rgb16-predictor-none-be.tif",
            true,
            ByteOrder::Big,
            1,
            1328,
        ),
        (
            "tiff-rgb16-predictor-lzw.tif",
            true,
            ByteOrder::Little,
            5,
            1529,
        ),
        (
            "tiff-rgb16-predictor-deflate-be.tif",
            true,
            ByteOrder::Big,
            8,
            385,
        ),
        (
            "tiff-rgb16-predictor-packbits.tif",
            true,
            ByteOrder::Little,
            32773,
            1337,
        ),
    ] {
        let raster = Raster {
            width: 16,
            height: 12,
            samples: 3,
            photometric: 2,
            values: if sixteen_bit { &rgb16 } else { &rgb8 },
            sixteen_bit,
            order,
            compression,
            predictor: true,
            rows_per_strip: 4,
            tile: None,
            planar: false,
        };
        write(name, &raster_tiff(&raster), expected);
    }

    // 23-24: 16x16 tiles over 40x20, so the right column and bottom row of
    // the 3x2 grid are partial.
    let rgb8: Vec<u16> = rgb_gradient(40, 20).into_iter().map(u16::from).collect();
    let tiled = Raster {
        width: 40,
        height: 20,
        samples: 3,
        photometric: 2,
        values: &rgb8,
        sixteen_bit: false,
        order: ByteOrder::Little,
        compression: 1,
        predictor: false,
        rows_per_strip: 0,
        tile: Some((16, 16)),
        planar: false,
    };
    write("tiff-rgb8-tiled.tif", &raster_tiff(&tiled), 4808);
    let rgba16: Vec<u16> = rgb16_pattern(40, 20)
        .chunks(3)
        .enumerate()
        .flat_map(|(pixel, rgb)| {
            let alpha = (pixel as u32 * 40503 % 65536) as u16;
            [rgb[0], rgb[1], rgb[2], alpha]
        })
        .collect();
    let tiled = Raster {
        samples: 4,
        values: &rgba16,
        sixteen_bit: true,
        order: ByteOrder::Big,
        compression: 8,
        predictor: true,
        ..tiled
    };
    write(
        "tiff-rgba16-tiled-predictor-deflate-be.tif",
        &raster_tiff(&tiled),
        1365,
    );

    // 25-26: separate planes, in strips and in tiles. The tiled one is 40x16:
    // the oracle's tiff 0.11.3 panics on planar tiles with a partial bottom
    // row, so only the right column is partial here.
    let rgb8: Vec<u16> = rgb_gradient(16, 12).into_iter().map(u16::from).collect();
    let planar = Raster {
        width: 16,
        height: 12,
        samples: 3,
        photometric: 2,
        values: &rgb8,
        sixteen_bit: false,
        order: ByteOrder::Little,
        compression: 5,
        predictor: false,
        rows_per_strip: 4,
        tile: None,
        planar: true,
    };
    write("tiff-rgb8-planar-lzw.tif", &raster_tiff(&planar), 887);
    let rgb16 = rgb16_pattern(40, 16);
    let planar = Raster {
        width: 40,
        height: 16,
        values: &rgb16,
        sixteen_bit: true,
        compression: 32773,
        predictor: true,
        tile: Some((16, 16)),
        ..planar
    };
    write(
        "tiff-rgb16-planar-tiled-predictor-packbits.tif",
        &raster_tiff(&planar),
        4339,
    );

    // 27-28: YCbCr from the generator; their references come from ffmpeg in
    // `regenerate_ffmpeg_fixtures`.
    write(
        "tiff-ycbcr-defaults-lzw.tif",
        &ycbcr_defaults_fixture(Vec::new()),
        471,
    );
    write("tiff-ycbcr-bt709-deflate.tif", &ycbcr_bt709_fixture(), 629);
}

fn set_values(tags: &mut [Tag], tag: u16, values: &[u32]) {
    for existing in tags.iter_mut().filter(|existing| existing.tag == tag) {
        existing.values = values.to_vec();
    }
}

fn ffmpeg(args: &[&str]) {
    let status = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .status()
        .expect("run ffmpeg");
    assert!(status.success(), "ffmpeg {args:?}");
}

#[test]
#[ignore]
fn regenerate_ffmpeg_fixtures() {
    let dir = fixtures_dir();
    let fixture = |name: &str| dir.join(name).to_str().expect("utf-8 path").to_string();
    let source = [
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=32x24:rate=1",
        "-frames:v",
        "1",
    ];
    // 16-bit, and YCbCr: ffmpeg writes yuv444p/422p/420p as Photometric 6
    // with 1x1, 2x1 and 2x2 subsampling and ReferenceBlackWhite
    // [15, 235, 128, 240, 128, 240].
    for (name, pixel_format, compression) in [
        ("tiff-rgb16-lzw.tif", "rgb48le", "lzw"),
        ("tiff-rgb16-deflate.tif", "rgb48le", "deflate"),
        ("tiff-rgb16-packbits.tif", "rgb48le", "packbits"),
        ("tiff-rgba16-none.tif", "rgba64le", "raw"),
        ("tiff-gray16-none.tif", "gray16le", "raw"),
        ("tiff-ycbcr444-none.tif", "yuv444p", "raw"),
        ("tiff-ycbcr422-lzw.tif", "yuv422p", "lzw"),
        ("tiff-ycbcr420-packbits.tif", "yuv420p", "packbits"),
        ("tiff-ycbcr420-deflate.tif", "yuv420p", "deflate"),
    ] {
        let path = fixture(name);
        let encode = [
            "-pix_fmt",
            pixel_format,
            "-compression_algo",
            compression,
            &path,
        ];
        ffmpeg(&[&source[..], &encode[..]].concat());
    }

    // References: ffmpeg decodes each YCbCr file to RGBA and stores it as a
    // plain uncompressed RGBA TIFF that the `image` oracle reads. ffmpeg's
    // TIFF decoder ignores ReferenceBlackWhite and YCbCrCoefficients and
    // needs YCbCrSubSampling, so range and matrix go to its scaler, and the
    // defaults fixture is decoded from a twin that names 2x2.
    let twin = std::env::temp_dir().join("primateria-tiff-ycbcr-defaults-twin.tif");
    let twin_tags = vec![Tag::short(YCBCR_SUBSAMPLING, &[2, 2])];
    std::fs::write(&twin, ycbcr_defaults_fixture(twin_tags)).expect("write twin");
    let twin = twin.to_str().expect("utf-8 path").to_string();
    for (source, range, matrix, reference) in [
        (
            "tiff-ycbcr444-none.tif",
            "limited",
            "bt601",
            "tiff-ycbcr444-none-ffmpeg-rgba.tif",
        ),
        (
            "tiff-ycbcr422-lzw.tif",
            "limited",
            "bt601",
            "tiff-ycbcr422-lzw-ffmpeg-rgba.tif",
        ),
        (
            "tiff-ycbcr420-packbits.tif",
            "limited",
            "bt601",
            "tiff-ycbcr420-packbits-ffmpeg-rgba.tif",
        ),
        (
            "tiff-ycbcr420-deflate.tif",
            "limited",
            "bt601",
            "tiff-ycbcr420-deflate-ffmpeg-rgba.tif",
        ),
        (
            "",
            "full",
            "bt601",
            "tiff-ycbcr-defaults-lzw-ffmpeg-rgba.tif",
        ),
        (
            "tiff-ycbcr-bt709-deflate.tif",
            "full",
            "bt709",
            "tiff-ycbcr-bt709-deflate-ffmpeg-rgba.tif",
        ),
    ] {
        let source = if source.is_empty() {
            twin.clone()
        } else {
            fixture(source)
        };
        // Nearest-neighbour chroma with accurate rounding, as the decoder does.
        let scale = format!(
            "scale=flags=neighbor+accurate_rnd+full_chroma_int:in_range={range}:in_color_matrix={matrix}"
        );
        let target = fixture(reference);
        let decode = ["-i", &source, "-vf", &scale, "-pix_fmt", "rgba"];
        ffmpeg(&[&decode[..], &["-compression_algo", "raw", &target]].concat());
    }
}

struct BitWriter {
    out: Vec<u8>,
    current: u8,
    bits: u8,
}

impl BitWriter {
    fn new() -> Self {
        BitWriter {
            out: Vec::new(),
            current: 0,
            bits: 0,
        }
    }

    fn write(&mut self, value: u16, width: u8) {
        for shift in (0..width).rev() {
            let bit = ((value >> shift) & 1) as u8;
            self.current = (self.current << 1) | bit;
            self.bits += 1;
            if self.bits == 8 {
                self.out.push(self.current);
                self.current = 0;
                self.bits = 0;
            }
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.current <<= 8 - self.bits;
            self.out.push(self.current);
        }
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lzw_literal_writer_round_trips() {
        for length in [128usize, 300] {
            let input: Vec<u8> = (0..length).map(|value| (value % 251) as u8).collect();
            let encoded = lzw_literal_encode(&input);
            assert_eq!(
                crate::lzw::decode(&encoded, input.len()).expect("decode"),
                input
            );
        }
    }

    #[test]
    fn packbits_writer_round_trips() {
        let input = {
            let mut bytes = vec![0x40u8; 72];
            bytes.extend((0..72u8).collect::<Vec<u8>>());
            bytes
        };
        let encoded = packbits_encode(&input);
        assert_eq!(
            crate::packbits::decode(&encoded, input.len()).expect("decode"),
            input
        );
    }
}
