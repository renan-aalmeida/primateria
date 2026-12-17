//! Baseline JPEG encoder: any pixel format in, `SOF0` out at
//! `EncodeOptions::quality` (default 90) and `EncodeOptions::subsampling`
//! (default 4:4:4).
//!
//! The pipeline is alpha compositing onto `EncodeOptions::background`,
//! RGB -> YCbCr, chroma averaged over each 2x1 (4:2:2) or 2x2 (4:2:0) box,
//! level shift, integer FDCT, Annex K quantisation, zig-zag,
//! Annex K Huffman coding, `0xFF00` stuffing, and one-bit padding of the
//! final byte. Right and bottom edges are replicated so partial blocks hold
//! real edge pixels. The result is deterministic.

use primateria_core::{
    EncodeOptions, Encoder, Error, ImageBuffer, Metadata, Object, PixelFormat, Result, Subsampling,
};

use crate::colour;
use crate::fdct::fdct_islow;
use crate::huffman::{
    EncodeTable, AC_CHROMA_BITS, AC_CHROMA_VALS, AC_LUMA_BITS, AC_LUMA_VALS, DC_CHROMA_BITS,
    DC_CHROMA_VALS, DC_LUMA_BITS, DC_LUMA_VALS,
};
use crate::quant::{scaled_table, ANNEX_K_CHROMA, ANNEX_K_LUMA, ZIGZAG};

/// Default encoder quality, matching libjpeg's curve at `-quality 90`.
pub(crate) const QUALITY: u32 = 90;

#[derive(Debug, Default, Clone, Copy)]
pub struct JpegEncoder;

impl Encoder for JpegEncoder {
    /// Converts the input to `Rgba8` first. `InvalidOption` when
    /// `opts.validate()` fails; `Corrupt("image buffer: size mismatch")`
    /// when the buffer length does not match its dimensions;
    /// `Corrupt("jpeg: pixel data size mismatch")` for a zero dimension;
    /// `LimitExceeded("dimension")` when width or height exceeds 65535, the
    /// largest value the 16-bit `SOF0` fields can hold;
    /// `meta.dpi` goes into the JFIF `APP0`, `meta.exif` into `APP1` and an
    /// RGB `meta.icc` into `APP2` (see `write_metadata`);
    /// `UnsupportedFeature("jpeg: subsampling")` for a subsampling other than
    /// 4:4:4, 4:2:2 and 4:2:0.
    fn encode(&self, obj: &Object, opts: &EncodeOptions) -> Result<Vec<u8>> {
        opts.validate()?;
        let image = obj.image()?;
        let buffer = image.buffer.to_format(PixelFormat::Rgba8)?;
        let expected = ImageBuffer::expected_len(buffer.width, buffer.height, PixelFormat::Rgba8)
            .ok_or(Error::Corrupt("jpeg: pixel data size mismatch"))?;
        if buffer.data.len() != expected || buffer.width == 0 || buffer.height == 0 {
            return Err(Error::Corrupt("jpeg: pixel data size mismatch"));
        }
        let width = u16::try_from(buffer.width).map_err(|_| Error::LimitExceeded("dimension"))?;
        let height = u16::try_from(buffer.height).map_err(|_| Error::LimitExceeded("dimension"))?;
        let quality = opts.quality().map_or(QUALITY, u32::from);
        // Luma blocks per chroma block, across and down.
        let factors = match opts.subsampling().unwrap_or(Subsampling::Y444) {
            Subsampling::Y444 => (1, 1),
            Subsampling::Y422 => (2, 1),
            Subsampling::Y420 => (2, 2),
            _ => return Err(Error::UnsupportedFeature("jpeg: subsampling")),
        };
        Ok(encode_rgba8(
            width,
            height,
            &buffer.data,
            quality,
            opts.background(),
            factors,
            &image.meta,
        ))
    }
}

/// One component's sample plane and sampling factors for the entropy coder.
pub(crate) struct EncComponent<'a> {
    pub h: u8,
    pub v: u8,
    pub samples: &'a [u8],
    pub sample_width: usize,
    pub sample_height: usize,
    pub quant_table: u8,
}

/// `(c*a + bg*(255-a) + 127) / 255` per channel: alpha 255 keeps `c`,
/// alpha 0 gives `bg`.
fn composite([r, g, b, a]: [u8; 4], background: [u8; 3]) -> [u8; 3] {
    let a = u32::from(a);
    let over = |c: u8, bg: u8| ((u32::from(c) * a + u32::from(bg) * (255 - a) + 127) / 255) as u8;
    [
        over(r, background[0]),
        over(g, background[1]),
        over(b, background[2]),
    ]
}

/// `rgba.len()` is `4 * width * height`; `quality` is `1..=100`; `(h, v)`
/// are the luma sampling factors, `(1, 1)`, `(2, 1)` or `(2, 2)`.
fn encode_rgba8(
    width: u16,
    height: u16,
    rgba: &[u8],
    quality: u32,
    background: [u8; 3],
    (h, v): (u8, u8),
    meta: &Metadata,
) -> Vec<u8> {
    let pixels = usize::from(width) * usize::from(height);
    let mut y = vec![0u8; pixels];
    let mut cb = vec![0u8; pixels];
    let mut cr = vec![0u8; pixels];
    for (index, &pixel) in rgba.as_chunks::<4>().0.iter().enumerate() {
        let [r, g, b] = composite(pixel, background);
        let (luma, blue, red) = colour::rgb_to_ycbcr(r, g, b);
        y[index] = luma;
        cb[index] = blue;
        cr[index] = red;
    }

    let sample_width = usize::from(width);
    let sample_height = usize::from(height);
    let (fx, fy) = (usize::from(h), usize::from(v));
    let (cb, cr) = if (fx, fy) == (1, 1) {
        (cb, cr)
    } else {
        (
            downsample(&cb, sample_width, sample_height, fx, fy),
            downsample(&cr, sample_width, sample_height, fx, fy),
        )
    };
    let chroma = |samples| EncComponent {
        h: 1,
        v: 1,
        samples,
        sample_width: sample_width.div_ceil(fx),
        sample_height: sample_height.div_ceil(fy),
        quant_table: 1,
    };
    let components = [
        EncComponent {
            h,
            v,
            samples: &y,
            sample_width,
            sample_height,
            quant_table: 0,
        },
        chroma(&cb),
        chroma(&cr),
    ];
    write_jpeg_at(width, height, &components, quality, meta)
}

/// The rounded mean of each `fx` x `fy` box of `plane`; boxes cut by the
/// right or bottom edge average the samples they hold.
fn downsample(plane: &[u8], width: usize, height: usize, fx: usize, fy: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(width.div_ceil(fx) * height.div_ceil(fy));
    for top in (0..height).step_by(fy) {
        let rows = top..(top + fy).min(height);
        for left in (0..width).step_by(fx) {
            let columns = left..(left + fx).min(width);
            let count = (rows.len() * columns.len()) as u32;
            let sum: u32 = rows
                .clone()
                .flat_map(|row| &plane[row * width + columns.start..row * width + columns.end])
                .map(|&sample| u32::from(sample))
                .sum();
            out.push(((sum + count / 2) / count) as u8);
        }
    }
    out
}

/// `write_jpeg_at` with the default quality.
#[cfg(test)]
pub(crate) fn write_jpeg(width: u16, height: u16, components: &[EncComponent<'_>]) -> Vec<u8> {
    write_jpeg_at(width, height, components, QUALITY, &Metadata::default())
}

/// Writes a complete baseline JPEG for the supplied component planes;
/// `quality` is `1..=100`.
fn write_jpeg_at(
    width: u16,
    height: u16,
    components: &[EncComponent<'_>],
    quality: u32,
    meta: &Metadata,
) -> Vec<u8> {
    let luma_quant = scaled_table(&ANNEX_K_LUMA, quality);
    let chroma_quant = scaled_table(&ANNEX_K_CHROMA, quality);

    let mut out = Vec::new();
    out.extend_from_slice(&[0xFF, 0xD8]); // SOI
    write_app0(&mut out, meta.dpi);
    write_metadata(&mut out, meta);
    write_dqt(&mut out, 0, &luma_quant);
    write_dqt(&mut out, 1, &chroma_quant);
    write_sof(&mut out, 0xC0, width, height, components);
    write_dht(&mut out, 0x00, &DC_LUMA_BITS, &DC_LUMA_VALS);
    write_dht(&mut out, 0x10, &AC_LUMA_BITS, &AC_LUMA_VALS);
    write_dht(&mut out, 0x01, &DC_CHROMA_BITS, &DC_CHROMA_VALS);
    write_dht(&mut out, 0x11, &AC_CHROMA_BITS, &AC_CHROMA_VALS);
    write_sos(&mut out, components);
    out.extend_from_slice(&encode_entropy(
        width,
        height,
        components,
        &luma_quant,
        &chroma_quant,
    ));
    out.extend_from_slice(&[0xFF, 0xD9]); // EOI
    out
}

/// JFIF 1.02 with `dpi` in dots per inch (units 1), or else units 0 with a
/// 1:1 density, which says only that pixels are square.
pub(crate) fn write_app0(out: &mut Vec<u8>, dpi: Option<(f32, f32)>) {
    let density = |dpi: f32| (dpi.round().min(65535.0) as u16).to_be_bytes();
    let (units, x, y) = match dpi {
        Some((x, y)) if x >= 0.5 && y >= 0.5 => (1, density(x), density(y)),
        _ => (0, [0, 1], [0, 1]),
    };
    out.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x10]);
    out.extend_from_slice(b"JFIF\0");
    out.extend_from_slice(&[0x01, 0x02, units, x[0], x[1], y[0], y[1], 0x00, 0x00]);
}

/// `ICC_PROFILE` data per `APP2` segment: 65535 less the length field, the
/// 12-byte tag and the chunk number and count.
const ICC_CHUNK: usize = 65535 - 2 - 12 - 2;

/// `meta.exif` as `APP1` `Exif` and an RGB `meta.icc` as `APP2`
/// `ICC_PROFILE` chunks. EXIF over one segment (65527 bytes), a profile over
/// 255 chunks, or a profile in another colour space than the YCbCr frame's
/// RGB is not written.
fn write_metadata(out: &mut Vec<u8>, meta: &Metadata) {
    let mut segment = |marker: u8, parts: &[&[u8]]| {
        let length = 2 + parts.iter().map(|part| part.len()).sum::<usize>();
        out.extend_from_slice(&[0xFF, marker]);
        out.extend_from_slice(&(length as u16).to_be_bytes());
        for part in parts {
            out.extend_from_slice(part);
        }
    };
    if let Some(exif) = meta
        .exif
        .as_deref()
        .filter(|exif| exif.len() <= 65535 - 2 - 6)
    {
        segment(0xE1, &[b"Exif\0\0", exif]);
    }
    let profile = meta
        .icc
        .as_deref()
        .filter(|_| meta.icc_colour_space() == Some(*b"RGB "));
    if let Some(profile) = profile {
        let count = profile.len().div_ceil(ICC_CHUNK);
        if let Ok(count) = u8::try_from(count) {
            for (index, chunk) in profile.chunks(ICC_CHUNK).enumerate() {
                segment(0xE2, &[b"ICC_PROFILE\0", &[index as u8 + 1, count], chunk]);
            }
        }
    }
}

pub(crate) fn write_dqt(out: &mut Vec<u8>, table_id: u8, table: &[u16; 64]) {
    out.extend_from_slice(&[0xFF, 0xDB]);
    out.extend_from_slice(&(2u16 + 1 + 64).to_be_bytes());
    out.push(table_id & 0x0F); // Pq = 0 (8-bit), Tq = table_id
    for &natural in &ZIGZAG {
        out.push(table[natural] as u8);
    }
}

/// Writes a frame header; `marker` is `0xC0` here, test fixtures also use `0xC2`.
pub(crate) fn write_sof(
    out: &mut Vec<u8>,
    marker: u8,
    width: u16,
    height: u16,
    components: &[EncComponent<'_>],
) {
    out.extend_from_slice(&[0xFF, marker]);
    let length = 2 + 6 + 3 * components.len() as u16;
    out.extend_from_slice(&length.to_be_bytes());
    out.push(8); // precision
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.push(components.len() as u8);
    for (index, component) in components.iter().enumerate() {
        out.push((index + 1) as u8);
        out.push((component.h << 4) | component.v);
        out.push(component.quant_table);
    }
}

pub(crate) fn write_dht(out: &mut Vec<u8>, selector: u8, counts: &[u8; 16], symbols: &[u8]) {
    out.extend_from_slice(&[0xFF, 0xC4]);
    let length = 2 + 1 + 16 + symbols.len() as u16;
    out.extend_from_slice(&length.to_be_bytes());
    out.push(selector);
    out.extend_from_slice(counts);
    out.extend_from_slice(symbols);
}

fn write_sos(out: &mut Vec<u8>, components: &[EncComponent<'_>]) {
    out.extend_from_slice(&[0xFF, 0xDA]);
    let length = 2 + 1 + 2 * components.len() as u16 + 3;
    out.extend_from_slice(&length.to_be_bytes());
    out.push(components.len() as u8);
    for (index, component) in components.iter().enumerate() {
        out.push((index + 1) as u8);
        let table = if component.quant_table == 0 { 0u8 } else { 1u8 };
        out.push((table << 4) | table);
    }
    out.extend_from_slice(&[0, 63, 0]); // Ss = 0, Se = 63, Ah = Al = 0
}

fn encode_entropy(
    width: u16,
    height: u16,
    components: &[EncComponent<'_>],
    luma_quant: &[u16; 64],
    chroma_quant: &[u16; 64],
) -> Vec<u8> {
    let max_h = u32::from(
        components
            .iter()
            .map(|component| component.h)
            .max()
            .unwrap_or(1),
    );
    let max_v = u32::from(
        components
            .iter()
            .map(|component| component.v)
            .max()
            .unwrap_or(1),
    );
    let mcu_cols = u32::from(width).div_ceil(max_h * 8);
    let mcu_rows = u32::from(height).div_ceil(max_v * 8);

    let dc_luma = EncodeTable::from_spec(&DC_LUMA_BITS, &DC_LUMA_VALS);
    let ac_luma = EncodeTable::from_spec(&AC_LUMA_BITS, &AC_LUMA_VALS);
    let dc_chroma = EncodeTable::from_spec(&DC_CHROMA_BITS, &DC_CHROMA_VALS);
    let ac_chroma = EncodeTable::from_spec(&AC_CHROMA_BITS, &AC_CHROMA_VALS);

    let mut writer = BitWriter::new();
    let mut predictors = vec![0i32; components.len()];
    for mcu_y in 0..mcu_rows {
        for mcu_x in 0..mcu_cols {
            for (index, component) in components.iter().enumerate() {
                let (quant, dc_table, ac_table) = if component.quant_table == 0 {
                    (luma_quant, &dc_luma, &ac_luma)
                } else {
                    (chroma_quant, &dc_chroma, &ac_chroma)
                };
                for block_y in 0..u32::from(component.v) {
                    for block_x in 0..u32::from(component.h) {
                        let coefficients = quantized_block(
                            component,
                            mcu_x * u32::from(component.h) + block_x,
                            mcu_y * u32::from(component.v) + block_y,
                            quant,
                        );
                        encode_block(
                            &mut writer,
                            &coefficients,
                            dc_table,
                            ac_table,
                            &mut predictors[index],
                        );
                    }
                }
            }
        }
    }
    writer.finish()
}

/// FDCT and quantisation of one block, in natural (row-major) order.
pub(crate) fn quantized_block(
    component: &EncComponent<'_>,
    block_x: u32,
    block_y: u32,
    quant: &[u16; 64],
) -> [i32; 64] {
    let mut transformed = [0i32; 64];
    fdct_islow(&fetch_block(component, block_x, block_y), &mut transformed);
    let mut coefficients = [0i32; 64];
    for (index, &value) in transformed.iter().enumerate() {
        coefficients[index] = quantize_at(value, index, quant);
    }
    coefficients
}

fn fetch_block(component: &EncComponent<'_>, block_x: u32, block_y: u32) -> [i32; 64] {
    let mut block = [0i32; 64];
    let last_x = component.sample_width.saturating_sub(1);
    let last_y = component.sample_height.saturating_sub(1);
    for y in 0..8 {
        let source_y = (block_y as usize * 8 + y).min(last_y);
        for x in 0..8 {
            let source_x = (block_x as usize * 8 + x).min(last_x);
            let sample = component
                .samples
                .get(source_y * component.sample_width + source_x)
                .copied()
                .unwrap_or(0);
            block[y * 8 + x] = i32::from(sample) - 128;
        }
    }
    block
}

/// Quantises one coefficient with the table entry for `index`.
fn quantize_at(coefficient: i32, index: usize, quant: &[u16; 64]) -> i32 {
    // jfdctint output is 8x the normalised DCT, so the divisor is 8 * quantval.
    let divisor = i64::from(quant[index]) * 8;
    let value = i64::from(coefficient);
    let rounded = if value < 0 {
        -((-value + divisor / 2) / divisor)
    } else {
        (value + divisor / 2) / divisor
    };
    (rounded as i32).clamp(-1023, 1023)
}

fn encode_block(
    writer: &mut BitWriter,
    coefficients: &[i32; 64],
    dc_table: &EncodeTable,
    ac_table: &EncodeTable,
    predictor: &mut i32,
) {
    let dc = coefficients[0];
    let diff = dc - *predictor;
    *predictor = dc;
    let (category, bits) = magnitude(diff);
    write_huffman(writer, dc_table, category as u8);
    writer.write_bits(bits, category);

    let mut run = 0u32;
    for k in 1..64 {
        let value = coefficients[ZIGZAG[k]];
        if value == 0 {
            run += 1;
            continue;
        }
        while run >= 16 {
            write_huffman(writer, ac_table, 0xF0);
            run -= 16;
        }
        let (category, bits) = magnitude(value);
        let symbol = ((run as u8) << 4) | category as u8;
        write_huffman(writer, ac_table, symbol);
        writer.write_bits(bits, category);
        run = 0;
    }
    if run > 0 {
        write_huffman(writer, ac_table, 0x00); // EOB
    }
}

pub(crate) fn magnitude(value: i32) -> (u32, u32) {
    if value == 0 {
        return (0, 0);
    }
    let absolute = value.unsigned_abs();
    let category = 32 - absolute.leading_zeros();
    let bits = if value < 0 {
        value.wrapping_sub(1) as u32 & ((1u32 << category) - 1)
    } else {
        absolute
    };
    (category, bits)
}

fn write_huffman(writer: &mut BitWriter, table: &EncodeTable, symbol: u8) {
    let (code, length) = table.code(symbol);
    debug_assert!(length > 0, "symbol {symbol} has no Huffman code");
    writer.write_bits(u32::from(code), u32::from(length));
}

pub(crate) struct BitWriter {
    out: Vec<u8>,
    accumulator: u32,
    bits: u32,
}

impl BitWriter {
    pub(crate) fn new() -> Self {
        BitWriter {
            out: Vec::new(),
            accumulator: 0,
            bits: 0,
        }
    }

    pub(crate) fn write_bits(&mut self, value: u32, count: u32) {
        let mut remaining = count;
        while remaining > 0 {
            remaining -= 1;
            let bit = (value >> remaining) & 1;
            self.accumulator = (self.accumulator << 1) | bit;
            self.bits += 1;
            if self.bits == 8 {
                self.emit();
            }
        }
    }

    fn emit(&mut self) {
        let byte = (self.accumulator & 0xFF) as u8;
        self.out.push(byte);
        if byte == 0xFF {
            self.out.push(0x00);
        }
        self.accumulator = 0;
        self.bits = 0;
    }

    pub(crate) fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            let padding = 8 - self.bits;
            self.accumulator = (self.accumulator << padding) | ((1u32 << padding) - 1);
            self.bits = 8;
            self.emit();
        }
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use primateria_core::{Decoder, Image, ImageBuffer};

    fn gradient(width: u32, height: u32) -> Vec<u8> {
        let mut data = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let r = (x * 255 / width.max(1)) as u8;
                let g = (y * 255 / height.max(1)) as u8;
                let b = (((x + y) * 255) / (width + height).max(1)) as u8;
                data.extend_from_slice(&[r, g, b, 255]);
            }
        }
        data
    }

    fn encode_rgba(width: u32, height: u32, data: Vec<u8>) -> Vec<u8> {
        let buffer = ImageBuffer::rgba8(width, height, data).unwrap();
        let object = Object::Image(Image::new(buffer));
        JpegEncoder
            .encode(&object, &EncodeOptions::default())
            .unwrap()
    }

    #[test]
    fn header_fields_are_baseline_444() {
        let jpeg = encode_rgba(8, 8, gradient(8, 8));
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        // APP0 is the first marker after SOI.
        assert_eq!(&jpeg[2..4], &[0xFF, 0xE0]);
        // SOF0: 3 components, all 1x1, quant tables 0/1/1.
        let sof = jpeg
            .windows(2)
            .position(|window| window == [0xFF, 0xC0])
            .unwrap();
        assert_eq!(jpeg[sof + 4], 8, "precision");
        assert_eq!(jpeg[sof + 9], 3, "component count");
        assert_eq!(
            &jpeg[sof + 10..sof + 19],
            &[1, 0x11, 0, 2, 0x11, 1, 3, 0x11, 1]
        );
        // SOS selectors: Y 0/0, Cb 1/1, Cr 1/1.
        let sos = jpeg
            .windows(2)
            .position(|window| window == [0xFF, 0xDA])
            .unwrap();
        assert_eq!(&jpeg[sos + 5..sos + 11], &[1, 0x00, 2, 0x11, 3, 0x11]);
        assert_eq!(&jpeg[jpeg.len() - 2..], &[0xFF, 0xD9]);
    }

    #[test]
    fn rgb8_encodes_like_opaque_rgba8() {
        let buffer = ImageBuffer::new(1, 1, PixelFormat::Rgb8, vec![1, 2, 3]).unwrap();
        let object = Object::Image(Image::new(buffer));
        let jpeg = JpegEncoder
            .encode(&object, &EncodeOptions::default())
            .unwrap();
        assert_eq!(jpeg, encode_rgba(1, 1, vec![1, 2, 3, 255]));
    }

    #[test]
    fn rejects_pixel_data_size_mismatch() {
        let buffer = ImageBuffer {
            width: 2,
            height: 2,
            format: PixelFormat::Rgba8,
            data: vec![0; 3],
        };
        let object = Object::Image(Image::new(buffer));
        let err = JpegEncoder
            .encode(&object, &EncodeOptions::default())
            .unwrap_err();
        assert!(matches!(err, Error::Corrupt("image buffer: size mismatch")));
    }

    #[test]
    fn rejects_width_above_the_sof0_limit() {
        let data = vec![0u8; 65_536 * 4];
        let buffer = ImageBuffer::rgba8(65_536, 1, data).unwrap();
        let object = Object::Image(Image::new(buffer));
        let err = JpegEncoder
            .encode(&object, &EncodeOptions::default())
            .unwrap_err();
        assert!(matches!(err, Error::LimitExceeded("dimension")));
    }

    #[test]
    fn encode_is_deterministic() {
        let first = encode_rgba(7, 5, gradient(7, 5));
        let second = encode_rgba(7, 5, gradient(7, 5));
        assert_eq!(first, second);
    }

    #[test]
    fn odd_dimensions_decode_with_the_oracle() {
        let (width, height) = (7u32, 5u32);
        let source = gradient(width, height);
        let jpeg = encode_rgba(width, height, source.clone());
        let oracle = image::load_from_memory(&jpeg)
            .expect("oracle decodes our jpeg")
            .to_rgba8();
        assert_eq!(oracle.width(), width);
        assert_eq!(oracle.height(), height);
        let mut total = 0u64;
        for (ours, theirs) in source
            .as_chunks::<4>()
            .0
            .iter()
            .zip(oracle.as_raw().as_chunks::<4>().0.iter())
        {
            for channel in 0..3 {
                total += u64::from(ours[channel].abs_diff(theirs[channel]));
            }
        }
        let mean = total as f64 / f64::from(width * height * 3);
        assert!(mean <= 3.0, "mean abs error {mean}");
    }

    #[test]
    fn self_round_trip_is_close() {
        let (width, height) = (16u32, 12u32);
        let source = gradient(width, height);
        let jpeg = encode_rgba(width, height, source.clone());
        let object = crate::decoder::JpegDecoder
            .decode(
                &jpeg,
                &primateria_core::DecodeContext::new(&primateria_core::Limits::default()),
            )
            .unwrap();
        let decoded = object.as_image().unwrap();
        assert_eq!(decoded.buffer.width, width);
        assert_eq!(decoded.buffer.height, height);
        let mut total = 0u64;
        for (ours, theirs) in source
            .as_chunks::<4>()
            .0
            .iter()
            .zip(decoded.buffer.data.as_chunks::<4>().0.iter())
        {
            for channel in 0..3 {
                total += u64::from(ours[channel].abs_diff(theirs[channel]));
            }
        }
        let mean = total as f64 / f64::from(width * height * 3);
        assert!(mean <= 5.0, "mean abs error {mean}");
    }

    #[test]
    fn composite_exact_values() {
        let white = EncodeOptions::default().background();
        let custom = [10, 20, 30];
        // Alpha 255 keeps the colour, alpha 0 is exactly the background.
        assert_eq!(composite([200, 100, 50, 255], white), [200, 100, 50]);
        assert_eq!(composite([200, 100, 50, 255], custom), [200, 100, 50]);
        assert_eq!(composite([200, 100, 50, 0], white), [255, 255, 255]);
        assert_eq!(composite([200, 100, 50, 0], custom), [10, 20, 30]);
        // (c*128 + bg*127 + 127) / 255.
        assert_eq!(composite([200, 100, 50, 128], white), [227, 177, 152]);
        assert_eq!(composite([200, 100, 50, 128], custom), [105, 60, 40]);
    }

    #[test]
    fn composite_is_identity_at_full_alpha_for_every_value() {
        for c in 0..=255u8 {
            assert_eq!(composite([c, c, c, 255], [0, 128, 255]), [c, c, c]);
            assert_eq!(composite([c, c, c, 0], [0, 128, 255]), [0, 128, 255]);
        }
    }

    #[test]
    fn final_byte_is_padded_with_one_bits() {
        let mut writer = BitWriter::new();
        writer.write_bits(0b101, 3);
        assert_eq!(writer.finish(), vec![0b1011_1111]);
    }
}
