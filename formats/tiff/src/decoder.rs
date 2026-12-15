//! TIFF decoder: validation, limits, strip geometry and RGBA assembly.

use midas_core::{Decoder, Error, Image, ImageBuffer, Limits, Object, Result};

use crate::header;
use crate::raster::{self, PaletteMap, Photometric};
use crate::tags::{self, Ifd};

#[derive(Debug, Default, Clone, Copy)]
pub struct TiffDecoder;

impl Decoder for TiffDecoder {
    fn decode(&self, input: &[u8], limits: &Limits) -> Result<Object> {
        limits.check_input_len(input.len())?;
        let parsed = header::parse_header(input)?;
        if parsed.big_tiff {
            return Err(Error::UnsupportedFeature("tiff: BigTIFF"));
        }
        let ifd = Ifd::parse(input, parsed.order, parsed.first_ifd)?;
        let info = read_info(&ifd)?;
        limits.check_dimensions(info.width, info.height)?;

        let strip_count = strip_count(info.height, info.rows_per_strip);
        let strip_count =
            usize::try_from(strip_count).map_err(|_| Error::Corrupt("tiff: image too large"))?;
        let width = raster::to_usize(u64::from(info.width))?;
        let samples = usize::from(info.samples);
        let sample_bytes = if info.sixteen_bit { 2 } else { 1 };
        let row_bytes_u64 = u64::from(info.width) * u64::from(info.samples) * sample_bytes;
        let row_bytes = raster::to_usize(row_bytes_u64)?;
        let out_row = width
            .checked_mul(4)
            .ok_or(Error::Corrupt("tiff: image too large"))?;
        let total = u64::from(info.width)
            .checked_mul(u64::from(info.height))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(Error::Corrupt("tiff: image too large"))?;
        let total = raster::to_usize(total)?;
        let mut out = vec![0u8; total];

        for index in 0..strip_count {
            let offset = *info
                .strip_offsets
                .get(index)
                .ok_or(Error::Corrupt("tiff: strip offsets"))?;
            let byte_count = *info
                .strip_byte_counts
                .get(index)
                .ok_or(Error::Corrupt("tiff: strip byte counts"))?;
            let end = u64::from(offset)
                .checked_add(u64::from(byte_count))
                .ok_or(Error::Corrupt("tiff: truncated data"))?;
            if end > input.len() as u64 {
                return Err(Error::Corrupt("tiff: truncated data"));
            }
            let offset = raster::to_usize(u64::from(offset))?;
            let byte_count = raster::to_usize(u64::from(byte_count))?;
            let strip_input = header::slice(input, offset, byte_count)?;

            let rows = rows_in_strip(index, info.height, info.rows_per_strip);
            let expected = u64::from(rows)
                .checked_mul(row_bytes_u64)
                .ok_or(Error::Corrupt("tiff: image too large"))?;
            let expected = raster::to_usize(expected)?;
            let decoded = raster::decompress(info.compression, strip_input, expected)?;
            if decoded.len() < expected {
                return Err(Error::Corrupt("tiff: strip too short"));
            }
            let strip = decoded
                .get(..expected)
                .ok_or(Error::Corrupt("tiff: strip too short"))?;

            for row in 0..rows as usize {
                let start = row
                    .checked_mul(row_bytes)
                    .ok_or(Error::Corrupt("tiff: image too large"))?;
                let end = start
                    .checked_add(row_bytes)
                    .ok_or(Error::Corrupt("tiff: image too large"))?;
                let row_data = strip
                    .get(start..end)
                    .ok_or(Error::Corrupt("tiff: strip too short"))?;
                let y = (index as u64) * u64::from(info.rows_per_strip) + row as u64;
                let out_start = y
                    .checked_mul(u64::from(info.width))
                    .and_then(|pixel| pixel.checked_mul(4))
                    .ok_or(Error::Corrupt("tiff: image too large"))?;
                let out_start = raster::to_usize(out_start)?;
                let out_end = out_start
                    .checked_add(out_row)
                    .ok_or(Error::Corrupt("tiff: image too large"))?;
                let target = out
                    .get_mut(out_start..out_end)
                    .ok_or(Error::Corrupt("tiff: image too large"))?;
                let row_data = raster::row_samples(
                    row_data,
                    info.sixteen_bit,
                    parsed.order,
                    info.predictor,
                    samples,
                );
                raster::expand_row(
                    &row_data,
                    width,
                    info.photometric,
                    samples,
                    info.associated_alpha,
                    info.palette.as_ref(),
                    target,
                )?;
            }
        }

        let buffer = ImageBuffer::rgba8(info.width, info.height, out)?;
        Ok(Object::Image(Image::new(buffer)))
    }
}

#[derive(Debug)]
pub(crate) struct ImageInfo {
    pub width: u32,
    pub height: u32,
    pub samples: u8,
    pub sixteen_bit: bool,
    pub compression: u16,
    pub predictor: bool,
    pub photometric: Photometric,
    pub rows_per_strip: u32,
    pub strip_offsets: Vec<u32>,
    pub strip_byte_counts: Vec<u32>,
    pub associated_alpha: bool,
    pub palette: Option<PaletteMap>,
}

pub(crate) fn read_info(ifd: &Ifd) -> Result<ImageInfo> {
    let width = ifd
        .scalar_u32(tags::IMAGE_WIDTH)?
        .ok_or(Error::Corrupt("tiff: missing required tag"))?;
    let height = ifd
        .scalar_u32(tags::IMAGE_LENGTH)?
        .ok_or(Error::Corrupt("tiff: missing required tag"))?;

    let photometric_value = ifd
        .scalar_u32(tags::PHOTOMETRIC)?
        .ok_or(Error::Corrupt("tiff: missing required tag"))?;
    let photometric = match photometric_value {
        0 => Photometric::WhiteIsZero,
        1 => Photometric::BlackIsZero,
        2 => Photometric::Rgb,
        3 => Photometric::Palette,
        _ => {
            return Err(Error::UnsupportedFeature(
                "tiff: photometric interpretation",
            ))
        }
    };

    let samples = ifd.scalar_u32(tags::SAMPLES_PER_PIXEL)?.unwrap_or(1);
    if !(1..=4).contains(&samples) {
        return Err(Error::UnsupportedFeature("tiff: samples per pixel"));
    }
    let samples = samples as u8;

    let bits = ifd
        .scalars_u16(tags::BITS_PER_SAMPLE)?
        .unwrap_or_else(|| vec![1]);
    if bits.len() != 1 && bits.len() != usize::from(samples) {
        return Err(Error::UnsupportedFeature("tiff: bits per sample"));
    }
    let sixteen_bit = match bits.first() {
        Some(8) => false,
        Some(16) if photometric != Photometric::Palette => true,
        _ => return Err(Error::UnsupportedFeature("tiff: bits per sample")),
    };
    if bits.iter().any(|&value| Some(&value) != bits.first()) {
        return Err(Error::UnsupportedFeature("tiff: bits per sample"));
    }
    let formats = ifd.scalars_u16(tags::SAMPLE_FORMAT)?.unwrap_or_default();
    if formats.iter().any(|&format| format != 1) {
        return Err(Error::UnsupportedFeature("tiff: sample format"));
    }

    let matrix_ok = matches!(
        (photometric_value, samples),
        (0, 1) | (0, 2) | (1, 1) | (1, 2) | (2, 3) | (2, 4) | (3, 1)
    );
    if !matrix_ok {
        return Err(Error::Corrupt("tiff: samples per pixel"));
    }

    let compression = match ifd.scalar_u32(tags::COMPRESSION)?.unwrap_or(1) {
        1 => 1u16,
        5 => 5,
        32773 => 32773,
        8 => 8,
        32946 => 32946,
        _ => return Err(Error::UnsupportedFeature("tiff: compression")),
    };

    if ifd.scalar_u32(tags::FILL_ORDER)?.unwrap_or(1) != 1 {
        return Err(Error::UnsupportedFeature("tiff: fill order"));
    }
    if ifd.scalar_u32(tags::ORIENTATION)?.unwrap_or(1) != 1 {
        return Err(Error::UnsupportedFeature("tiff: orientation"));
    }
    if ifd.scalar_u32(tags::PLANAR_CONFIGURATION)?.unwrap_or(1) != 1 {
        return Err(Error::UnsupportedFeature("tiff: planar configuration 2"));
    }
    let predictor = match ifd.scalar_u32(tags::PREDICTOR)?.unwrap_or(1) {
        1 => false,
        2 => true,
        3 => return Err(Error::UnsupportedFeature("tiff: floating point predictor")),
        _ => return Err(Error::Corrupt("tiff: predictor")),
    };
    if ifd.contains(tags::TILE_WIDTH) || ifd.contains(tags::TILE_LENGTH) {
        return Err(Error::UnsupportedFeature("tiff: tiled image"));
    }

    let rows_per_strip = ifd.scalar_u32(tags::ROWS_PER_STRIP)?.unwrap_or(u32::MAX);
    if rows_per_strip == 0 {
        return Err(Error::Corrupt("tiff: rows per strip"));
    }
    let strip_count = strip_count(height, rows_per_strip);

    let strip_offsets = ifd
        .scalars_u32(tags::STRIP_OFFSETS)?
        .ok_or(Error::Corrupt("tiff: strip offsets"))?;
    if (strip_offsets.len() as u64) < strip_count {
        return Err(Error::Corrupt("tiff: strip offsets"));
    }
    let strip_byte_counts = ifd
        .scalars_u32(tags::STRIP_BYTE_COUNTS)?
        .ok_or(Error::Corrupt("tiff: strip byte counts"))?;
    if (strip_byte_counts.len() as u64) < strip_count {
        return Err(Error::Corrupt("tiff: strip byte counts"));
    }

    let extra_samples = ifd.scalars_u16(tags::EXTRA_SAMPLES)?;
    let associated_alpha = match samples {
        4 => match extra_samples
            .as_ref()
            .and_then(|values| values.first().copied())
        {
            Some(1) => true,
            Some(2) => false,
            _ => return Err(Error::Corrupt("tiff: extra samples")),
        },
        1 | 3 => {
            if extra_samples.is_some() {
                return Err(Error::Corrupt("tiff: extra samples"));
            }
            false
        }
        2 => match extra_samples
            .as_ref()
            .and_then(|values| values.first().copied())
        {
            None => false,
            Some(1) => true,
            Some(2) => false,
            _ => return Err(Error::Corrupt("tiff: extra samples")),
        },
        _ => false,
    };

    let palette = if photometric == Photometric::Palette {
        let colormap = ifd
            .scalars_u16(tags::COLOR_MAP)?
            .ok_or(Error::Corrupt("tiff: colormap"))?;
        Some(PaletteMap::from_colormap(&colormap)?)
    } else {
        None
    };

    Ok(ImageInfo {
        width,
        height,
        samples,
        sixteen_bit,
        compression,
        predictor,
        photometric,
        rows_per_strip,
        strip_offsets,
        strip_byte_counts,
        associated_alpha,
        palette,
    })
}

pub(crate) fn strip_count(height: u32, rows_per_strip: u32) -> u64 {
    if rows_per_strip == 0 {
        return 0;
    }
    u64::from(height).div_ceil(u64::from(rows_per_strip))
}

fn rows_in_strip(index: usize, height: u32, rows_per_strip: u32) -> u32 {
    let start = (index as u64) * u64::from(rows_per_strip);
    let remaining = u64::from(height).saturating_sub(start);
    remaining.min(u64::from(rows_per_strip)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture_gen::{build_tiff, words, Tag};
    use crate::header::ByteOrder;

    fn standard(
        width: u32,
        height: u32,
        photometric: u32,
        samples: u32,
        compression: u32,
        rows_per_strip: u32,
        strip_count: usize,
    ) -> Vec<Tag> {
        vec![
            Tag::short(tags::IMAGE_WIDTH, &[width]),
            Tag::short(tags::IMAGE_LENGTH, &[height]),
            Tag::short(
                tags::BITS_PER_SAMPLE,
                &vec![8; usize::try_from(samples).unwrap_or(1)],
            ),
            Tag::short(tags::COMPRESSION, &[compression]),
            Tag::short(tags::PHOTOMETRIC, &[photometric]),
            Tag::long(tags::STRIP_OFFSETS, &vec![0; strip_count]),
            Tag::short(tags::SAMPLES_PER_PIXEL, &[samples]),
            Tag::short(tags::ROWS_PER_STRIP, &[rows_per_strip]),
            Tag::long(tags::STRIP_BYTE_COUNTS, &vec![0; strip_count]),
            Tag::short(tags::PLANAR_CONFIGURATION, &[1]),
        ]
    }

    fn set(tags: &mut Vec<Tag>, tag: Tag) {
        tags.retain(|existing| existing.tag != tag.tag);
        tags.push(tag);
    }

    fn build(tags: &[Tag], strips: &[Vec<u8>]) -> Vec<u8> {
        build_tiff(ByteOrder::Little, tags, strips)
    }

    fn decode(bytes: &[u8]) -> Result<Object> {
        TiffDecoder.decode(bytes, &Limits::default())
    }

    fn decode_error(bytes: &[u8]) -> Error {
        TiffDecoder
            .decode(bytes, &Limits::default())
            .expect_err("must fail")
    }

    fn entry_offset(bytes: &[u8], tag: u16) -> Option<usize> {
        let count = u16::from_le_bytes(bytes.get(8..10)?.try_into().ok()?);
        for index in 0..usize::from(count) {
            let base = 10 + index * 12;
            let entry_tag = u16::from_le_bytes(bytes.get(base..base + 2)?.try_into().ok()?);
            if entry_tag == tag {
                return Some(base);
            }
        }
        None
    }

    fn patch_count(bytes: &mut [u8], tag: u16, count: u32) {
        if let Some(base) = entry_offset(bytes, tag) {
            bytes[base + 4..base + 8].copy_from_slice(&count.to_le_bytes());
        }
    }

    fn patch_value(bytes: &mut [u8], tag: u16, value: u32) {
        if let Some(base) = entry_offset(bytes, tag) {
            bytes[base + 8..base + 12].copy_from_slice(&value.to_le_bytes());
        }
    }

    #[test]
    fn decodes_rgb8_single_strip() {
        let strips = vec![vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]];
        let bytes = build(&standard(2, 2, 2, 3, 1, 2, 1), &strips);
        let object = decode(&bytes).expect("decode");
        let image = object.as_image().expect("image");
        assert_eq!(image.buffer.width, 2);
        assert_eq!(image.buffer.height, 2);
        assert_eq!(image.buffer.format, midas_core::PixelFormat::Rgba8);
        assert_eq!(image.color, midas_core::ColorSpace::Srgb);
        assert_eq!(image.meta, midas_core::Metadata::default());
        assert_eq!(
            image.buffer.data,
            vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]
        );
    }

    #[test]
    fn decodes_multiple_strips() {
        let strips = vec![
            vec![1, 2, 3, 4, 5, 6],
            vec![7, 8, 9, 10, 11, 12],
            vec![13, 14, 15, 16, 17, 18],
        ];
        let bytes = build(&standard(2, 3, 2, 3, 1, 1, 3), &strips);
        let object = decode(&bytes).expect("decode");
        let image = object.as_image().expect("image");
        assert_eq!(
            image.buffer.data,
            vec![
                1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255, 13, 14, 15, 255, 16, 17,
                18, 255
            ]
        );
    }

    #[test]
    fn decodes_gray8_white_is_zero() {
        let bytes = build(&standard(2, 1, 0, 1, 1, 1, 1), &[vec![7, 8]]);
        let object = decode(&bytes).expect("decode");
        let image = object.as_image().expect("image");
        assert_eq!(
            image.buffer.data,
            vec![248, 248, 248, 255, 247, 247, 247, 255]
        );
    }

    #[test]
    fn decodes_palette8() {
        let mut colormap = Vec::new();
        for _channel in 0..3 {
            for index in 0..256u32 {
                colormap.push(index * 257);
            }
        }
        let mut tags = standard(2, 1, 3, 1, 1, 1, 1);
        tags.push(Tag::short(tags::COLOR_MAP, &colormap));
        let bytes = build(&tags, &[vec![5, 255]]);
        let object = decode(&bytes).expect("decode");
        let image = object.as_image().expect("image");
        assert_eq!(image.buffer.data, vec![5, 5, 5, 255, 255, 255, 255, 255]);
    }

    #[test]
    fn missing_width_is_missing_required_tag() {
        let mut tags = standard(2, 1, 1, 1, 1, 1, 1);
        tags.retain(|tag| tag.tag != tags::IMAGE_WIDTH);
        let bytes = build(&tags, &[vec![1, 2]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: missing required tag")
        ));
    }

    #[test]
    fn missing_height_is_missing_required_tag() {
        let mut tags = standard(2, 1, 1, 1, 1, 1, 1);
        tags.retain(|tag| tag.tag != tags::IMAGE_LENGTH);
        let bytes = build(&tags, &[vec![1, 2]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: missing required tag")
        ));
    }

    #[test]
    fn missing_photometric_is_missing_required_tag() {
        let mut tags = standard(2, 1, 1, 1, 1, 1, 1);
        tags.retain(|tag| tag.tag != tags::PHOTOMETRIC);
        let bytes = build(&tags, &[vec![1, 2]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: missing required tag")
        ));
    }

    #[test]
    fn bits_per_sample_not_eight_is_unsupported() {
        let mut tags = standard(1, 1, 2, 3, 1, 1, 1);
        set(&mut tags, Tag::short(tags::BITS_PER_SAMPLE, &[1]));
        let bytes = build(&tags, &[vec![0; 3]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::UnsupportedFeature("tiff: bits per sample")
        ));
    }

    #[test]
    fn decodes_rgb16_in_both_byte_orders_with_image_rounding() {
        // (v + 128) / 257, the `image` crate's u16 -> u8 rounding.
        let values = [0u16, 128, 129, 65535, 32767, 383];
        for order in [ByteOrder::Little, ByteOrder::Big] {
            let mut tags = standard(2, 1, 2, 3, 1, 1, 1);
            set(&mut tags, Tag::short(tags::BITS_PER_SAMPLE, &[16, 16, 16]));
            let bytes = build_tiff(order, &tags, &[words(order, &values)]);
            let object = decode(&bytes).expect("decode");
            let image = object.as_image().expect("image");
            assert_eq!(
                image.buffer.data,
                vec![0, 0, 1, 255, 255, 127, 1, 255],
                "{order:?}"
            );
        }
    }

    #[test]
    fn decodes_gray16_white_is_zero() {
        let mut tags = standard(3, 1, 0, 1, 1, 1, 1);
        set(&mut tags, Tag::short(tags::BITS_PER_SAMPLE, &[16]));
        let bytes = build(&tags, &[words(ByteOrder::Little, &[0, 65535, 384])]);
        let object = decode(&bytes).expect("decode");
        let image = object.as_image().expect("image");
        assert_eq!(
            image.buffer.data,
            vec![255, 255, 255, 255, 0, 0, 0, 255, 254, 254, 254, 255]
        );
    }

    #[test]
    fn short_sixteen_bit_strip_is_strip_too_short() {
        let mut tags = standard(1, 1, 2, 3, 1, 1, 1);
        set(&mut tags, Tag::short(tags::BITS_PER_SAMPLE, &[16, 16, 16]));
        let bytes = build(&tags, &[vec![0; 5]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: strip too short")
        ));
    }

    #[test]
    fn mixed_bit_depths_are_unsupported() {
        let mut tags = standard(1, 1, 2, 3, 1, 1, 1);
        set(&mut tags, Tag::short(tags::BITS_PER_SAMPLE, &[8, 16, 8]));
        let bytes = build(&tags, &[vec![0; 4]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::UnsupportedFeature("tiff: bits per sample")
        ));
    }

    #[test]
    fn sixteen_bit_palette_is_unsupported() {
        let mut tags = standard(1, 1, 3, 1, 1, 1, 1);
        set(&mut tags, Tag::short(tags::BITS_PER_SAMPLE, &[16]));
        let bytes = build(&tags, &[vec![0; 2]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::UnsupportedFeature("tiff: bits per sample")
        ));
    }

    #[test]
    fn non_uint_sample_format_is_unsupported() {
        for (bits, format) in [(16u32, 3u32), (8, 2)] {
            let mut tags = standard(1, 1, 1, 1, 1, 1, 1);
            set(&mut tags, Tag::short(tags::BITS_PER_SAMPLE, &[bits]));
            tags.push(Tag::short(tags::SAMPLE_FORMAT, &[format]));
            let bytes = build(&tags, &[vec![0; 2]]);
            assert!(
                matches!(
                    decode_error(&bytes),
                    Error::UnsupportedFeature("tiff: sample format")
                ),
                "bits {bits} format {format}"
            );
        }
    }

    #[test]
    fn bits_count_neither_one_nor_samples_is_unsupported() {
        let mut tags = standard(1, 1, 2, 3, 1, 1, 1);
        set(&mut tags, Tag::short(tags::BITS_PER_SAMPLE, &[8, 8]));
        let bytes = build(&tags, &[vec![0; 3]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::UnsupportedFeature("tiff: bits per sample")
        ));
    }

    #[test]
    fn unsupported_compression_is_unsupported() {
        let mut tags = standard(1, 1, 2, 3, 1, 1, 1);
        set(&mut tags, Tag::short(tags::COMPRESSION, &[7]));
        let bytes = build(&tags, &[vec![0; 3]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::UnsupportedFeature("tiff: compression")
        ));
    }

    #[test]
    fn cmyk_photometric_is_unsupported() {
        let mut tags = standard(1, 1, 2, 3, 1, 1, 1);
        set(&mut tags, Tag::short(tags::PHOTOMETRIC, &[5]));
        let bytes = build(&tags, &[vec![0; 3]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::UnsupportedFeature("tiff: photometric interpretation")
        ));
    }

    #[test]
    fn fill_order_two_is_unsupported() {
        let mut tags = standard(1, 1, 2, 3, 1, 1, 1);
        tags.push(Tag::short(tags::FILL_ORDER, &[2]));
        let bytes = build(&tags, &[vec![0; 3]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::UnsupportedFeature("tiff: fill order")
        ));
    }

    #[test]
    fn orientation_two_is_unsupported() {
        let mut tags = standard(1, 1, 2, 3, 1, 1, 1);
        tags.push(Tag::short(tags::ORIENTATION, &[2]));
        let bytes = build(&tags, &[vec![0; 3]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::UnsupportedFeature("tiff: orientation")
        ));
    }

    #[test]
    fn samples_above_four_is_unsupported() {
        let mut tags = standard(1, 1, 2, 5, 1, 1, 1);
        set(&mut tags, Tag::short(tags::SAMPLES_PER_PIXEL, &[5]));
        let bytes = build(&tags, &[vec![0; 5]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::UnsupportedFeature("tiff: samples per pixel")
        ));
    }

    #[test]
    fn photometric_sample_matrix_is_enforced() {
        for (photometric, samples) in [(2u32, 2u32), (1, 3), (3, 2)] {
            let tags = standard(1, 1, photometric, samples, 1, 1, 1);
            let bytes = build(&tags, &[vec![0; samples as usize]]);
            assert!(
                matches!(
                    decode_error(&bytes),
                    Error::Corrupt("tiff: samples per pixel")
                ),
                "photometric {photometric} samples {samples}"
            );
        }
    }

    #[test]
    fn planar_configuration_two_is_unsupported() {
        let mut tags = standard(1, 1, 2, 3, 1, 1, 1);
        set(&mut tags, Tag::short(tags::PLANAR_CONFIGURATION, &[2]));
        let bytes = build(&tags, &[vec![0; 3]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::UnsupportedFeature("tiff: planar configuration 2")
        ));
    }

    #[test]
    fn horizontal_predictor_undoes_8_bit_differences_per_row() {
        let mut tags = standard(3, 2, 2, 3, 1, 2, 1);
        tags.push(Tag::short(tags::PREDICTOR, &[2]));
        let strip = vec![
            10, 20, 30, 1, 2, 3, 255, 0, 1, // row 0, wraps on the last red
            5, 6, 7, 1, 1, 1, 1, 1, 1, // row 1 restarts from its own first pixel
        ];
        let bytes = build(&tags, &[strip]);
        let object = decode(&bytes).expect("decode");
        let image = object.as_image().expect("image");
        assert_eq!(
            image.buffer.data,
            vec![
                10, 20, 30, 255, 11, 22, 33, 255, 10, 22, 34, 255, //
                5, 6, 7, 255, 6, 7, 8, 255, 7, 8, 9, 255,
            ]
        );
    }

    #[test]
    fn horizontal_predictor_wraps_16_bit_samples_before_rounding() {
        let mut tags = standard(3, 1, 1, 1, 1, 1, 1);
        set(&mut tags, Tag::short(tags::BITS_PER_SAMPLE, &[16]));
        tags.push(Tag::short(tags::PREDICTOR, &[2]));
        // 65000, 65000 + 1000 = 464 (mod 2^16), 464 + 65535 = 463.
        let strip = words(ByteOrder::Big, &[65000, 1000, 65535]);
        let bytes = build_tiff(ByteOrder::Big, &tags, &[strip]);
        let object = decode(&bytes).expect("decode");
        let image = object.as_image().expect("image");
        assert_eq!(
            image.buffer.data,
            vec![253, 253, 253, 255, 2, 2, 2, 255, 2, 2, 2, 255]
        );
    }

    #[test]
    fn floating_point_predictor_is_unsupported() {
        let mut tags = standard(1, 1, 2, 3, 1, 1, 1);
        tags.push(Tag::short(tags::PREDICTOR, &[3]));
        let bytes = build(&tags, &[vec![0; 3]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::UnsupportedFeature("tiff: floating point predictor")
        ));
    }

    #[test]
    fn unknown_predictor_is_corrupt() {
        let mut tags = standard(1, 1, 2, 3, 1, 1, 1);
        tags.push(Tag::short(tags::PREDICTOR, &[4]));
        let bytes = build(&tags, &[vec![0; 3]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: predictor")
        ));
    }

    #[test]
    fn tile_width_is_unsupported() {
        for tile_tag in [tags::TILE_WIDTH, tags::TILE_LENGTH] {
            let mut tags = standard(1, 1, 2, 3, 1, 1, 1);
            tags.push(Tag::short(tile_tag, &[16]));
            let bytes = build(&tags, &[vec![0; 3]]);
            assert!(matches!(
                decode_error(&bytes),
                Error::UnsupportedFeature("tiff: tiled image")
            ));
        }
    }

    #[test]
    fn rows_per_strip_zero_is_corrupt() {
        let mut tags = standard(1, 1, 2, 3, 1, 0, 1);
        set(&mut tags, Tag::short(tags::ROWS_PER_STRIP, &[0]));
        let bytes = build(&tags, &[vec![0; 3]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: rows per strip")
        ));
    }

    #[test]
    fn strip_offsets_shorter_than_strip_count_is_corrupt() {
        let strips = vec![vec![0], vec![0], vec![0]];
        let mut bytes = build(&standard(1, 3, 1, 1, 1, 1, 3), &strips);
        patch_count(&mut bytes, tags::STRIP_OFFSETS, 1);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: strip offsets")
        ));
    }

    #[test]
    fn strip_byte_counts_shorter_than_strip_count_is_corrupt() {
        let strips = vec![vec![0], vec![0], vec![0]];
        let mut bytes = build(&standard(1, 3, 1, 1, 1, 1, 3), &strips);
        patch_count(&mut bytes, tags::STRIP_BYTE_COUNTS, 1);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: strip byte counts")
        ));
    }

    #[test]
    fn strip_past_input_is_truncated_data() {
        let mut bytes = build(&standard(1, 1, 1, 1, 1, 1, 1), &[vec![7]]);
        let past = (bytes.len() + 10) as u32;
        patch_value(&mut bytes, tags::STRIP_OFFSETS, past);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: truncated data")
        ));
    }

    #[test]
    fn short_strip_is_strip_too_short() {
        let bytes = build(&standard(1, 1, 1, 1, 1, 1, 1), &[Vec::new()]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: strip too short")
        ));
    }

    #[test]
    fn longer_strip_is_accepted() {
        let bytes = build(&standard(1, 1, 1, 1, 1, 1, 1), &[vec![7, 99]]);
        let object = decode(&bytes).expect("decode");
        let image = object.as_image().expect("image");
        assert_eq!(image.buffer.data, vec![7, 7, 7, 255]);
    }

    #[test]
    fn missing_extra_samples_with_four_samples_is_corrupt() {
        let bytes = build(&standard(1, 1, 2, 4, 1, 1, 1), &[vec![1, 2, 3, 4]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: extra samples")
        ));
    }

    #[test]
    fn extra_samples_value_three_is_corrupt() {
        let mut tags = standard(1, 1, 2, 4, 1, 1, 1);
        tags.push(Tag::short(tags::EXTRA_SAMPLES, &[3]));
        let bytes = build(&tags, &[vec![1, 2, 3, 4]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: extra samples")
        ));
    }

    #[test]
    fn extra_samples_without_a_spare_sample_is_corrupt() {
        let mut tags = standard(1, 1, 1, 1, 1, 1, 1);
        tags.push(Tag::short(tags::EXTRA_SAMPLES, &[2]));
        let bytes = build(&tags, &[vec![7]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: extra samples")
        ));
    }

    #[test]
    fn palette_without_colormap_is_corrupt() {
        let bytes = build(&standard(1, 1, 3, 1, 1, 1, 1), &[vec![7]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: colormap")
        ));
    }

    #[test]
    fn colormap_wrong_length_is_corrupt() {
        let mut tags = standard(1, 1, 3, 1, 1, 1, 1);
        tags.push(Tag::short(tags::COLOR_MAP, &vec![0; 500]));
        let bytes = build(&tags, &[vec![7]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: colormap")
        ));
    }

    #[test]
    fn dimensions_over_pixel_limit_are_rejected() {
        let bytes = build(&standard(20, 20, 2, 3, 1, 20, 1), &[Vec::new()]);
        let limits = Limits {
            max_pixels: 100,
            ..Limits::default()
        };
        let error = TiffDecoder.decode(&bytes, &limits).unwrap_err();
        assert!(matches!(error, Error::LimitExceeded("pixels")));
    }

    #[test]
    fn dimension_over_max_is_rejected() {
        let bytes = build(&standard(8, 2, 2, 3, 1, 2, 1), &[Vec::new()]);
        let limits = Limits {
            max_dimension: 4,
            ..Limits::default()
        };
        let error = TiffDecoder.decode(&bytes, &limits).unwrap_err();
        assert!(matches!(error, Error::LimitExceeded("dimension")));
    }

    #[test]
    fn input_over_byte_limit_is_rejected() {
        let bytes = build(&standard(2, 2, 2, 3, 1, 2, 1), &[vec![0; 12]]);
        let limits = Limits {
            max_input_bytes: 8,
            ..Limits::default()
        };
        let error = TiffDecoder.decode(&bytes, &limits).unwrap_err();
        assert!(matches!(error, Error::LimitExceeded("input bytes")));
    }

    #[test]
    fn zero_width_uses_core_dimension_error() {
        let bytes = build(&standard(0, 6, 1, 1, 1, 6, 1), &[Vec::new()]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("dimensions: zero")
        ));
    }

    #[test]
    fn bigtiff_is_unsupported_feature() {
        let mut bytes = b"II".to_vec();
        bytes.extend_from_slice(&43u16.to_le_bytes());
        bytes.extend_from_slice(&8u16.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&16u64.to_le_bytes());
        assert!(matches!(
            decode_error(&bytes),
            Error::UnsupportedFeature("tiff: BigTIFF")
        ));
    }

    #[test]
    fn ifd_duplicate_tag_first_wins_end_to_end() {
        let mut tags = standard(2, 1, 1, 1, 1, 1, 1);
        tags.push(Tag::short(tags::IMAGE_WIDTH, &[4]));
        let bytes = build(&tags, &[vec![7, 8]]);
        let object = decode(&bytes).expect("decode");
        let image = object.as_image().expect("image");
        assert_eq!(image.buffer.width, 2);
        assert_eq!(image.buffer.data, vec![7, 7, 7, 255, 8, 8, 8, 255]);
    }
}
