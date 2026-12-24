//! TIFF decoder: validation, limits, pages, strip and tile geometry and RGBA assembly.

use std::collections::HashSet;

use primateria_core::{
    DecodeContext, Decoder, Error, Image, ImageBuffer, Limits, Object, Result, Sequence,
};

use crate::header;
use crate::raster::{self, PaletteMap, Photometric, YCbCr};
use crate::tags::{self, Ifd};

/// How many times `Limits::max_pixels` the pages of one file may have together.
const PAGES: u64 = 4;

/// Decodes the first image of a file and the pages after it. Smaller copies of a page and
/// masks (`NewSubfileType` 1 and 4) are passed over. A page that cannot be read, after the
/// first, ends the document and sets [`Image::more`].
#[derive(Debug, Default, Clone, Copy)]
pub struct TiffDecoder;

impl Decoder for TiffDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let parsed = header::parse_header(input)?;
        if parsed.big_tiff {
            return Err(Error::UnsupportedFeature("tiff: BigTIFF"));
        }
        let ifd = Ifd::parse(input, parsed.order, parsed.first_ifd)?;
        let mut image = decode_page(input, parsed.order, &ifd, limits)?;

        let mut pages = Vec::new();
        let mut pixels = image.buffer.pixel_count();
        let mut seen = HashSet::from([parsed.first_ifd]);
        let mut next = ifd.next;
        while next != 0 && seen.insert(next) {
            let Ok(ifd) = Ifd::parse(input, parsed.order, next) else {
                image.more = true;
                break;
            };
            next = ifd.next;
            if matches!(ifd.scalar_u32(tags::NEW_SUBFILE_TYPE), Ok(Some(kind)) if kind & 5 != 0) {
                continue;
            }
            if ctx.stops_at_first() {
                image.more = true;
                break;
            }
            match decode_page(input, parsed.order, &ifd, limits) {
                Ok(page) => {
                    pixels += page.buffer.pixel_count();
                    if pixels > limits.max_pixels.saturating_mul(PAGES) {
                        return Err(Error::LimitExceeded("pixels"));
                    }
                    pages.push(page);
                }
                Err(error @ Error::LimitExceeded(_)) => return Err(error),
                Err(_) => {
                    image.more = true;
                    break;
                }
            }
        }
        if !pages.is_empty() {
            image.sequence = Some(Sequence::Pages(pages));
        }
        Ok(Object::Image(image))
    }
}

/// The image of one IFD.
fn decode_page(
    input: &[u8],
    order: header::ByteOrder,
    ifd: &Ifd<'_>,
    limits: &Limits,
) -> Result<Image> {
    let info = read_info(ifd)?;
    limits.check_dimensions(info.width, info.height)?;
    if info.tiled {
        limits.check_dimensions(info.chunk_width, info.chunk_height)?;
    }

    let total = u64::from(info.width)
        .checked_mul(u64::from(info.height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(Error::Corrupt("tiff: image too large"))?;
    let mut out = vec![0u8; raster::to_usize(total)?];

    let across = chunk_count(info.width, info.chunk_width);
    let down = chunk_count(info.height, info.chunk_height);
    let mut position = 0usize;
    for chunk_row in 0..down {
        for chunk_col in 0..across {
            // Both origins lie inside the image, so they fit a u32.
            let x0 = (chunk_col * u64::from(info.chunk_width)) as u32;
            let y0 = (chunk_row * u64::from(info.chunk_height)) as u32;
            decode_chunk(input, &info, order, position, x0, y0, &mut out)?;
            position += 1;
        }
    }

    let mut image = Image::new(ImageBuffer::rgba8(info.width, info.height, out)?);
    // Ancillary: an unreadable or out-of-range Orientation reads as 1.
    image.meta.orientation = match ifd.scalar_u32(tags::ORIENTATION) {
        Ok(None) => None,
        Ok(Some(value @ 1..=8)) => Some(value as u8),
        _ => Some(1),
    };
    // Also ancillary: unreadable tags read as no profile and no DPI.
    image.meta.icc = match ifd.bytes(tags::ICC_PROFILE) {
        Ok(Some(profile)) if !profile.is_empty() => Some(profile.to_vec()),
        _ => None,
    };
    image.meta.dpi = resolution_dpi(ifd);
    Ok(image)
}

/// `XResolution` and `YResolution` in `ResolutionUnit` 2 (inch, the default)
/// or 3 (cm), as dots per inch; unit 1 has no absolute size.
fn resolution_dpi(ifd: &Ifd<'_>) -> Option<(f32, f32)> {
    let x = *ifd.rationals(tags::X_RESOLUTION).ok()??.first()?;
    let y = *ifd.rationals(tags::Y_RESOLUTION).ok()??.first()?;
    let scale = match ifd.scalar_u32(tags::RESOLUTION_UNIT) {
        Ok(None | Some(2)) => 1.0,
        Ok(Some(3)) => 2.54,
        _ => return None,
    };
    (x > 0.0 && y > 0.0).then_some(((x * scale) as f32, (y * scale) as f32))
}

/// Decodes the strip or tile at grid `position`, whose top-left pixel is
/// (`x0`, `y0`), into its visible part of the RGBA output.
fn decode_chunk(
    input: &[u8],
    info: &ImageInfo,
    order: header::ByteOrder,
    position: usize,
    x0: u32,
    y0: u32,
    out: &mut [u8],
) -> Result<()> {
    let too_large = || Error::Corrupt("tiff: image too large");
    let columns = info.chunk_width.min(info.width - x0);
    let rows = info.chunk_height.min(info.height - y0);
    // A strip holds only the rows left in the image; a tile is always whole.
    let stored_rows = if info.tiled { info.chunk_height } else { rows };
    let stored_rows = raster::to_usize(u64::from(stored_rows))?;
    let samples = usize::from(info.samples);

    // The visible pixels, interleaved, as 8-bit samples.
    let columns = raster::to_usize(u64::from(columns))?;
    let row_len = columns.checked_mul(samples).ok_or_else(too_large)?;
    let rows = raster::to_usize(u64::from(rows))?;
    let mut pixels = vec![0u8; row_len.checked_mul(rows).ok_or_else(too_large)?];
    match info.ycbcr.filter(YCbCr::subsampled) {
        Some(ycbcr) => read_subsampled(
            input,
            info,
            position,
            ycbcr,
            stored_rows,
            columns,
            &mut pixels,
        )?,
        None => read_planes(
            input,
            info,
            order,
            position,
            stored_rows,
            row_len,
            &mut pixels,
        )?,
    }

    if let Some(ycbcr) = info.ycbcr {
        for pixel in pixels.as_chunks_mut::<3>().0 {
            *pixel = ycbcr.to_rgb(*pixel);
        }
    }

    let width = u64::from(info.width);
    for (row, values) in pixels.chunks_exact(row_len).enumerate() {
        let start = (u64::from(y0) + row as u64)
            .checked_mul(width)
            .and_then(|pixel| pixel.checked_add(u64::from(x0)))
            .and_then(|pixel| pixel.checked_mul(4))
            .ok_or_else(too_large)?;
        let start = raster::to_usize(start)?;
        let target = out
            .get_mut(start..start + columns * 4)
            .ok_or_else(too_large)?;
        raster::expand_row(
            values,
            columns,
            info.photometric,
            samples,
            info.associated_alpha,
            info.palette.as_ref(),
            target,
        )?;
    }
    Ok(())
}

/// Fills `pixels` (rows of `row_len` interleaved samples) from the chunk at
/// `position`; with planar data each sample comes from its own plane's chunk.
fn read_planes(
    input: &[u8],
    info: &ImageInfo,
    order: header::ByteOrder,
    position: usize,
    stored_rows: usize,
    row_len: usize,
    pixels: &mut [u8],
) -> Result<()> {
    let too_large = || Error::Corrupt("tiff: image too large");
    let samples = usize::from(info.samples);
    let (planes, plane_samples) = if info.planar {
        (samples, 1)
    } else {
        (1, samples)
    };
    let sample_bytes = if info.sixteen_bit { 2 } else { 1 };
    let row_bytes = raster::to_usize(u64::from(info.chunk_width))?
        .checked_mul(plane_samples * sample_bytes)
        .ok_or_else(too_large)?;
    let expected = row_bytes.checked_mul(stored_rows).ok_or_else(too_large)?;
    for plane in 0..planes {
        let index = plane
            .checked_mul(info.chunks_per_plane)
            .and_then(|first| first.checked_add(position))
            .ok_or_else(too_large)?;
        let data = read_chunk(input, info, index, expected)?;
        // chunk_width and samples are validated non-zero, so no chunk is empty.
        for (stored, target) in data
            .chunks_exact(row_bytes)
            .zip(pixels.chunks_exact_mut(row_len))
        {
            let values = raster::row_samples(
                stored,
                info.sixteen_bit,
                order,
                info.predictor,
                plane_samples,
            );
            for (pixel, value) in target
                .chunks_exact_mut(samples)
                .zip(values.chunks_exact(plane_samples))
            {
                pixel
                    .get_mut(plane..plane + plane_samples)
                    .ok_or_else(too_large)?
                    .copy_from_slice(value);
            }
        }
    }
    Ok(())
}

/// Fills `pixels` (Y, Cb, Cr, `columns` wide) from a chunk of subsampled
/// YCbCr data units.
fn read_subsampled(
    input: &[u8],
    info: &ImageInfo,
    position: usize,
    ycbcr: YCbCr,
    stored_rows: usize,
    columns: usize,
    pixels: &mut [u8],
) -> Result<()> {
    let too_large = || Error::Corrupt("tiff: image too large");
    let (horizontal, vertical) = (ycbcr.horizontal, ycbcr.vertical);
    let blocks_across = raster::to_usize(u64::from(info.chunk_width))?.div_ceil(horizontal);
    let expected = stored_rows
        .div_ceil(vertical)
        .checked_mul(blocks_across)
        .and_then(|units| units.checked_mul(horizontal * vertical + 2))
        .ok_or_else(too_large)?;
    let data = read_chunk(input, info, position, expected)?;
    let data = data.get(..expected).ok_or_else(too_large)?;
    raster::upsample_ycbcr(data, horizontal, vertical, blocks_across, columns, pixels);
    Ok(())
}

/// The decompressed bytes of chunk `index`, at least `expected` long.
fn read_chunk(input: &[u8], info: &ImageInfo, index: usize, expected: usize) -> Result<Vec<u8>> {
    let offset = *info
        .chunk_offsets
        .get(index)
        .ok_or(info.chunk_error("tiff: strip offsets", "tiff: tile offsets"))?;
    let byte_count = *info
        .chunk_byte_counts
        .get(index)
        .ok_or(info.chunk_error("tiff: strip byte counts", "tiff: tile byte counts"))?;
    let end = u64::from(offset)
        .checked_add(u64::from(byte_count))
        .ok_or(Error::Corrupt("tiff: truncated data"))?;
    if end > input.len() as u64 {
        return Err(Error::Corrupt("tiff: truncated data"));
    }
    let offset = raster::to_usize(u64::from(offset))?;
    let byte_count = raster::to_usize(u64::from(byte_count))?;
    let chunk = header::slice(input, offset, byte_count)?;
    let decoded = raster::decompress(info.compression, chunk, expected)?;
    if decoded.len() < expected {
        return Err(info.chunk_error("tiff: strip too short", "tiff: tile too short"));
    }
    Ok(decoded)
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
    /// Strips are `width` by RowsPerStrip; tiles are TileWidth by TileLength.
    pub tiled: bool,
    /// PlanarConfiguration 2: one run of `chunks_per_plane` chunks per sample.
    pub planar: bool,
    pub chunks_per_plane: usize,
    pub chunk_width: u32,
    pub chunk_height: u32,
    pub chunk_offsets: Vec<u32>,
    pub chunk_byte_counts: Vec<u32>,
    pub associated_alpha: bool,
    pub palette: Option<PaletteMap>,
    /// Photometric 6; `photometric` is then `Rgb`, the conversion's output.
    pub ycbcr: Option<YCbCr>,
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
        // Converted to RGB before the row expansion.
        6 => Photometric::Rgb,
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
        Some(16) if !matches!(photometric_value, 3 | 6) => true,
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
        (0, 1) | (0, 2) | (1, 1) | (1, 2) | (2, 3) | (2, 4) | (3, 1) | (6, 3)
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
    let planar = match ifd.scalar_u32(tags::PLANAR_CONFIGURATION)?.unwrap_or(1) {
        1 => false,
        2 => true,
        _ => return Err(Error::Corrupt("tiff: planar configuration")),
    };
    let predictor = match ifd.scalar_u32(tags::PREDICTOR)?.unwrap_or(1) {
        1 => false,
        2 => true,
        3 => return Err(Error::UnsupportedFeature("tiff: floating point predictor")),
        _ => return Err(Error::Corrupt("tiff: predictor")),
    };
    let tiled = ifd.contains(tags::TILE_WIDTH) || ifd.contains(tags::TILE_LENGTH);
    let (chunk_width, chunk_height) = if tiled {
        let tile_width = ifd.scalar_u32(tags::TILE_WIDTH)?.unwrap_or(0);
        let tile_length = ifd.scalar_u32(tags::TILE_LENGTH)?.unwrap_or(0);
        if tile_width == 0 || tile_length == 0 {
            return Err(Error::Corrupt("tiff: tile size"));
        }
        (tile_width, tile_length)
    } else {
        let rows_per_strip = ifd.scalar_u32(tags::ROWS_PER_STRIP)?.unwrap_or(u32::MAX);
        if rows_per_strip == 0 {
            return Err(Error::Corrupt("tiff: rows per strip"));
        }
        (width, rows_per_strip)
    };
    let per_plane = chunk_count(width, chunk_width) * chunk_count(height, chunk_height);
    let planes = if planar { u64::from(samples) } else { 1 };
    let chunks = per_plane
        .checked_mul(planes)
        .ok_or(Error::Corrupt("tiff: image too large"))?;
    // Strips may list spare entries; a tile table must match the grid exactly.
    let fits = |len: usize| {
        let len = len as u64;
        if tiled {
            len == chunks
        } else {
            len >= chunks
        }
    };
    let (offsets_tag, counts_tag, offsets_error, counts_error) = if tiled {
        (
            tags::TILE_OFFSETS,
            tags::TILE_BYTE_COUNTS,
            "tiff: tile offsets",
            "tiff: tile byte counts",
        )
    } else {
        (
            tags::STRIP_OFFSETS,
            tags::STRIP_BYTE_COUNTS,
            "tiff: strip offsets",
            "tiff: strip byte counts",
        )
    };
    let chunk_offsets = ifd
        .scalars_u32(offsets_tag)?
        .filter(|values| fits(values.len()))
        .ok_or(Error::Corrupt(offsets_error))?;
    let chunk_byte_counts = ifd
        .scalars_u32(counts_tag)?
        .filter(|values| fits(values.len()))
        .ok_or(Error::Corrupt(counts_error))?;

    let ycbcr = if photometric_value == 6 {
        Some(read_ycbcr(ifd)?)
    } else {
        None
    };
    if let Some(ycbcr) = ycbcr.filter(YCbCr::subsampled) {
        if planar {
            return Err(Error::UnsupportedFeature("tiff: planar YCbCr subsampling"));
        }
        if predictor {
            return Err(Error::UnsupportedFeature(
                "tiff: predictor with YCbCr subsampling",
            ));
        }
        // Section 21: ImageWidth, ImageLength, TileWidth and TileLength are
        // multiples of the factors, and so is RowsPerStrip unless one strip
        // holds the whole image.
        let (horizontal, vertical) = (ycbcr.horizontal as u32, ycbcr.vertical as u32);
        let whole_strip = !tiled && chunk_height >= height;
        if width % horizontal != 0
            || height % vertical != 0
            || chunk_width % horizontal != 0
            || (chunk_height % vertical != 0 && !whole_strip)
        {
            return Err(Error::Corrupt("tiff: ycbcr subsampling"));
        }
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
        tiled,
        planar,
        // Fits: the offset table holds at least this many entries.
        chunks_per_plane: per_plane as usize,
        chunk_width,
        chunk_height,
        chunk_offsets,
        chunk_byte_counts,
        associated_alpha,
        palette,
        ycbcr,
    })
}

/// YCbCrSubSampling, YCbCrCoefficients and ReferenceBlackWhite with the
/// TIFF 6.0 section 21 defaults: 2x2 and the CCIR 601-1 luma coefficients.
fn read_ycbcr(ifd: &Ifd) -> Result<YCbCr> {
    let factors = ifd
        .scalars_u16(tags::YCBCR_SUBSAMPLING)?
        .unwrap_or_else(|| vec![2, 2]);
    let (horizontal, vertical) = match factors[..] {
        [horizontal @ (1 | 2 | 4), vertical @ (1 | 2 | 4)] if vertical <= horizontal => {
            (usize::from(horizontal), usize::from(vertical))
        }
        _ => return Err(Error::Corrupt("tiff: ycbcr subsampling")),
    };
    let luma = match ifd.rationals(tags::YCBCR_COEFFICIENTS)?.as_deref() {
        None => [0.299, 0.587, 0.114],
        Some(&[red, green, blue]) if green > 0.0 => [red, green, blue],
        Some(_) => return Err(Error::Corrupt("tiff: ycbcr coefficients")),
    };
    // Section 21 requires ReferenceBlackWhite and calls the RGB default
    // inappropriate; without the tag, use section 20's no-headroom YCbCr
    // values [0, 255, 128, 255, 128, 255], as libtiff does.
    let reference = match ifd.rationals(tags::REFERENCE_BLACK_WHITE)?.as_deref() {
        None => [0.0, 255.0, 128.0, 255.0, 128.0, 255.0],
        Some(&[y_black, y_white, cb_black, cb_white, cr_black, cr_white])
            if y_black != y_white && cb_black != cb_white && cr_black != cr_white =>
        {
            [y_black, y_white, cb_black, cb_white, cr_black, cr_white]
        }
        Some(_) => return Err(Error::Corrupt("tiff: reference black white")),
    };
    Ok(YCbCr {
        horizontal,
        vertical,
        luma,
        reference,
    })
}

impl ImageInfo {
    fn chunk_error(&self, strip: &'static str, tile: &'static str) -> Error {
        Error::Corrupt(if self.tiled { tile } else { strip })
    }
}

/// Strips or tiles needed to cover `length` pixels; zero for a zero chunk.
fn chunk_count(length: u32, chunk: u32) -> u64 {
    if chunk == 0 {
        return 0;
    }
    u64::from(length).div_ceil(u64::from(chunk))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture_gen::{build_tiff, words, Tag};
    use crate::header::ByteOrder;
    use primateria_core::Limits;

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

    fn decode(bytes: &[u8]) -> Result<Object<'static>> {
        TiffDecoder
            .decode(bytes, &DecodeContext::new(&Limits::default()))
            .map(Object::into_owned)
    }

    fn decode_error(bytes: &[u8]) -> Error {
        TiffDecoder
            .decode(bytes, &DecodeContext::new(&Limits::default()))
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
        assert_eq!(image.buffer.format, primateria_core::PixelFormat::Rgba8);
        assert_eq!(image.color, primateria_core::ColorSpace::Srgb);
        assert_eq!(image.meta, primateria_core::Metadata::default());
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

    /// YCbCr strips: `standard` with Photometric 6 plus `extra` tags.
    fn ycbcr(width: u32, height: u32, rows: u32, extra: Vec<Tag>, strips: &[Vec<u8>]) -> Vec<u8> {
        let mut tags = standard(width, height, 6, 3, 1, rows, strips.len());
        tags.extend(extra);
        build(&tags, strips)
    }

    fn subsampling(horizontal: u32, vertical: u32) -> Tag {
        Tag::short(tags::YCBCR_SUBSAMPLING, &[horizontal, vertical])
    }

    fn gray_of(object: &Object) -> Vec<u8> {
        let image = object.as_image().expect("image");
        let rgba = &image.buffer.data;
        assert!(rgba
            .chunks(4)
            .all(|pixel| pixel[0] == pixel[1] && pixel[1] == pixel[2]));
        rgba.iter().step_by(4).copied().collect()
    }

    #[test]
    fn decodes_default_2x2_ycbcr_data_units_in_place() {
        // No YCbCrSubSampling tag means 2x2; neutral chroma keeps Y as gray.
        let units = vec![1, 2, 5, 6, 128, 128, 3, 4, 7, 8, 128, 128];
        let object = decode(&ycbcr(4, 2, 2, vec![], &[units])).expect("decode");
        assert_eq!(gray_of(&object), vec![1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn decodes_2x1_ycbcr_with_reference_black_white() {
        let reference = Tag::rational(
            tags::REFERENCE_BLACK_WHITE,
            &[(16, 1), (235, 1), (128, 1), (240, 1), (128, 1), (240, 1)],
        );
        let units = vec![16, 235, 128, 128, 126, 126, 128, 128];
        let extra = vec![subsampling(2, 1), reference];
        let object = decode(&ycbcr(4, 1, 1, extra, &[units])).expect("decode");
        assert_eq!(gray_of(&object), vec![0, 255, 128, 128]);
    }

    #[test]
    fn decodes_2x2_ycbcr_tiles_with_a_partial_bottom_row() {
        // 4x2 image in one 4x4 tile: four data units, the last two hidden.
        let mut tags = standard(4, 2, 6, 3, 1, 2, 1);
        tags.retain(|tag| ![tags::STRIP_OFFSETS, tags::STRIP_BYTE_COUNTS].contains(&tag.tag));
        tags.extend([
            Tag::short(tags::TILE_WIDTH, &[4]),
            Tag::short(tags::TILE_LENGTH, &[4]),
            Tag::long(tags::TILE_OFFSETS, &[0]),
            Tag::long(tags::TILE_BYTE_COUNTS, &[0]),
        ]);
        let mut tile = vec![1, 2, 5, 6, 128, 128, 3, 4, 7, 8, 128, 128];
        tile.extend([99; 12]);
        let object = decode(&build(&tags, &[tile])).expect("decode");
        assert_eq!(gray_of(&object), vec![1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn decodes_1x1_ycbcr_with_default_bt601_coefficients() {
        let object = decode(&ycbcr(
            1,
            1,
            1,
            vec![subsampling(1, 1)],
            &[vec![128, 128, 160]],
        ))
        .expect("decode");
        let image = object.as_image().expect("image");
        assert_eq!(image.buffer.data, vec![173, 105, 128, 255]);
    }

    #[test]
    fn ycbcr_coefficients_tag_sets_the_matrix() {
        let bt709 = Tag::rational(
            tags::YCBCR_COEFFICIENTS,
            &[(2126, 10000), (7152, 10000), (722, 10000)],
        );
        let extra = vec![subsampling(1, 1), bt709];
        let object = decode(&ycbcr(1, 1, 1, extra, &[vec![128, 128, 160]])).expect("decode");
        let image = object.as_image().expect("image");
        assert_eq!(image.buffer.data, vec![178, 113, 128, 255]);
    }

    #[test]
    fn odd_sizes_with_subsampling_are_corrupt() {
        let cases = [
            ycbcr(3, 2, 2, vec![], &[vec![0; 12]]),
            ycbcr(4, 3, 4, vec![], &[vec![0; 24]]),
            // RowsPerStrip must be a multiple of the vertical factor.
            ycbcr(4, 4, 1, vec![], &vec![vec![0; 12]; 4]),
        ];
        for (index, bytes) in cases.iter().enumerate() {
            assert!(
                matches!(
                    decode_error(bytes),
                    Error::Corrupt("tiff: ycbcr subsampling")
                ),
                "case {index}"
            );
        }
        let mut tags = standard(4, 2, 6, 3, 1, 2, 1);
        tags.retain(|tag| ![tags::STRIP_OFFSETS, tags::STRIP_BYTE_COUNTS].contains(&tag.tag));
        tags.extend([
            Tag::short(tags::TILE_WIDTH, &[3]),
            Tag::short(tags::TILE_LENGTH, &[2]),
            Tag::long(tags::TILE_OFFSETS, &[0, 0]),
            Tag::long(tags::TILE_BYTE_COUNTS, &[0, 0]),
        ]);
        let bytes = build(&tags, &[vec![0; 12], vec![0; 12]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: ycbcr subsampling")
        ));
    }

    #[test]
    fn truncated_subsampled_strip_is_strip_too_short() {
        let bytes = ycbcr(4, 2, 2, vec![], &[vec![0; 11]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: strip too short")
        ));
    }

    #[test]
    fn invalid_subsampling_values_are_corrupt() {
        for values in [vec![3, 1], vec![1, 2], vec![2], vec![0, 0]] {
            let extra = vec![Tag::short(tags::YCBCR_SUBSAMPLING, &values)];
            let bytes = ycbcr(4, 4, 4, extra, &[vec![0; 48]]);
            assert!(
                matches!(
                    decode_error(&bytes),
                    Error::Corrupt("tiff: ycbcr subsampling")
                ),
                "{values:?}"
            );
        }
    }

    #[test]
    fn broken_ycbcr_rationals_are_corrupt() {
        let flat = Tag::rational(
            tags::REFERENCE_BLACK_WHITE,
            &[(0, 1), (0, 1), (128, 1), (255, 1), (128, 1), (255, 1)],
        );
        let no_green = Tag::rational(tags::YCBCR_COEFFICIENTS, &[(1, 2), (0, 1), (1, 2)]);
        let zero_denominator = Tag::rational(tags::YCBCR_COEFFICIENTS, &[(1, 0), (1, 1), (1, 1)]);
        for (tag, message) in [
            (flat, "tiff: reference black white"),
            (no_green, "tiff: ycbcr coefficients"),
            (zero_denominator, "tiff: rational"),
        ] {
            let bytes = ycbcr(1, 1, 1, vec![subsampling(1, 1), tag], &[vec![0; 3]]);
            let error = decode_error(&bytes);
            assert!(
                matches!(error, Error::Corrupt(found) if found == message),
                "{message}: {error:?}"
            );
        }
    }

    #[test]
    fn jpeg_and_16_bit_ycbcr_are_unsupported() {
        for compression in [6u32, 7] {
            let mut tags = standard(2, 2, 6, 3, compression, 2, 1);
            tags.push(subsampling(2, 2));
            let bytes = build(&tags, &[vec![0; 6]]);
            assert!(matches!(
                decode_error(&bytes),
                Error::UnsupportedFeature("tiff: compression")
            ));
        }
        let mut tags = standard(1, 1, 6, 3, 1, 1, 1);
        set(&mut tags, Tag::short(tags::BITS_PER_SAMPLE, &[16, 16, 16]));
        tags.push(subsampling(1, 1));
        let bytes = build(&tags, &[vec![0; 6]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::UnsupportedFeature("tiff: bits per sample")
        ));
    }

    #[test]
    fn subsampled_ycbcr_with_planes_or_predictor_is_unsupported() {
        let planar = Tag::short(tags::PLANAR_CONFIGURATION, &[2]);
        let predictor = Tag::short(tags::PREDICTOR, &[2]);
        for (tag, message) in [
            (planar, "tiff: planar YCbCr subsampling"),
            (predictor, "tiff: predictor with YCbCr subsampling"),
        ] {
            let mut tags = standard(2, 2, 6, 3, 1, 2, 3);
            set(&mut tags, tag);
            let bytes = build(&tags, &[vec![0; 6], vec![0; 6], vec![0; 6]]);
            let error = decode_error(&bytes);
            assert!(
                matches!(error, Error::UnsupportedFeature(found) if found == message),
                "{message}: {error:?}"
            );
        }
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
    fn orientation_tag_fills_metadata_and_keeps_pixels() {
        let strips = vec![vec![1, 2, 3, 4, 5, 6]];
        for (value, expected) in [
            (2, Some(2)),
            (6, Some(6)),
            (8, Some(8)),
            (0, Some(1)),
            (9, Some(1)),
        ] {
            let mut tags = standard(2, 1, 2, 3, 1, 1, 1);
            tags.push(Tag::short(tags::ORIENTATION, &[value]));
            let object = decode(&build(&tags, &strips)).expect("decode");
            let image = object.as_image().expect("image");
            assert_eq!(image.meta.orientation, expected, "orientation {value}");
            assert_eq!((image.buffer.width, image.buffer.height), (2, 1));
            assert_eq!(image.buffer.data, [1, 2, 3, 255, 4, 5, 6, 255]);
        }
        // Unreadable (RATIONAL, not SHORT): still decodes, as orientation 1.
        let mut tags = standard(2, 1, 2, 3, 1, 1, 1);
        tags.push(Tag::rational(tags::ORIENTATION, &[(6, 1)]));
        let object = decode(&build(&tags, &strips)).expect("decode");
        assert_eq!(object.as_image().unwrap().meta.orientation, Some(1));
    }

    #[test]
    fn resolution_tags_fill_dpi_in_inches() {
        let strips = vec![vec![1, 2, 3]];
        let dpi = |unit: Option<u32>, x: (u32, u32)| {
            let mut tags = standard(1, 1, 2, 3, 1, 1, 1);
            tags.push(Tag::rational(tags::X_RESOLUTION, &[x]));
            tags.push(Tag::rational(tags::Y_RESOLUTION, &[(150, 1)]));
            if let Some(unit) = unit {
                tags.push(Tag::short(tags::RESOLUTION_UNIT, &[unit]));
            }
            let object = decode(&build(&tags, &strips)).expect("decode");
            object.as_image().unwrap().meta.dpi
        };
        assert_eq!(dpi(None, (300, 1)), Some((300.0, 150.0)), "inch by default");
        assert_eq!(dpi(Some(2), (600, 2)), Some((300.0, 150.0)));
        assert_eq!(dpi(Some(3), (100, 1)), Some((254.0, 381.0)));
        assert_eq!(dpi(Some(1), (300, 1)), None, "no absolute unit");
        assert_eq!(
            dpi(None, (300, 0)),
            None,
            "a zero denominator still decodes"
        );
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
    fn decodes_planar_strips_plane_by_plane() {
        // Two strips per plane, stored R0 R1 G0 G1 B0 B1.
        let mut tags = standard(2, 2, 2, 3, 1, 1, 6);
        set(&mut tags, Tag::short(tags::PLANAR_CONFIGURATION, &[2]));
        let strips = vec![
            vec![1, 2],
            vec![3, 4],
            vec![11, 12],
            vec![13, 14],
            vec![21, 22],
            vec![23, 24],
        ];
        let object = decode(&build(&tags, &strips)).expect("decode");
        let image = object.as_image().expect("image");
        assert_eq!(
            image.buffer.data,
            vec![
                1, 11, 21, 255, 2, 12, 22, 255, //
                3, 13, 23, 255, 4, 14, 24, 255,
            ]
        );
    }

    #[test]
    fn planar_predictor_differences_within_each_plane() {
        let mut tags = standard(3, 1, 2, 3, 1, 1, 3);
        set(&mut tags, Tag::short(tags::PLANAR_CONFIGURATION, &[2]));
        tags.push(Tag::short(tags::PREDICTOR, &[2]));
        let strips = vec![vec![10, 1, 1], vec![20, 2, 2], vec![30, 3, 3]];
        let object = decode(&build(&tags, &strips)).expect("decode");
        let image = object.as_image().expect("image");
        assert_eq!(
            image.buffer.data,
            vec![10, 20, 30, 255, 11, 22, 33, 255, 12, 24, 36, 255]
        );
    }

    #[test]
    fn decodes_planar_tiles_with_partial_right_and_bottom_edges() {
        // The 3x3 gray tiles above as plane 0 plus an alpha plane, four 2x2
        // tiles each, padded with 99. The oracle panics on this layout (a
        // partial bottom row of planar tiles), so it is pinned here.
        let tags = vec![
            Tag::short(tags::IMAGE_WIDTH, &[3]),
            Tag::short(tags::IMAGE_LENGTH, &[3]),
            Tag::short(tags::BITS_PER_SAMPLE, &[8, 8]),
            Tag::short(tags::COMPRESSION, &[1]),
            Tag::short(tags::PHOTOMETRIC, &[1]),
            Tag::short(tags::SAMPLES_PER_PIXEL, &[2]),
            Tag::short(tags::PLANAR_CONFIGURATION, &[2]),
            Tag::short(tags::TILE_WIDTH, &[2]),
            Tag::short(tags::TILE_LENGTH, &[2]),
            Tag::long(tags::TILE_OFFSETS, &[0; 8]),
            Tag::long(tags::TILE_BYTE_COUNTS, &[0; 8]),
        ];
        let mut tiles = gray_tiles();
        tiles.extend([
            vec![101, 102, 104, 105],
            vec![103, 99, 106, 99],
            vec![107, 108, 99, 99],
            vec![109, 99, 99, 99],
        ]);
        let object = decode(&build(&tags, &tiles)).expect("decode");
        let image = object.as_image().expect("image");
        let expected: Vec<u8> = (1..=9u8)
            .flat_map(|value| [value, value, value, value + 100])
            .collect();
        assert_eq!(image.buffer.data, expected);
    }

    #[test]
    fn planar_tables_must_cover_every_plane() {
        let mut tags = standard(2, 2, 2, 3, 1, 1, 6);
        set(&mut tags, Tag::short(tags::PLANAR_CONFIGURATION, &[2]));
        let mut bytes = build(&tags, &vec![vec![0, 0]; 6]);
        patch_count(&mut bytes, tags::STRIP_OFFSETS, 5);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: strip offsets")
        ));
    }

    #[test]
    fn unknown_planar_configuration_is_corrupt() {
        let mut tags = standard(1, 1, 2, 3, 1, 1, 1);
        set(&mut tags, Tag::short(tags::PLANAR_CONFIGURATION, &[3]));
        let bytes = build(&tags, &[vec![0; 3]]);
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: planar configuration")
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

    /// Gray 3x3 in 2x2 tiles: a 2x2 grid whose right column and bottom row
    /// are partial. Tiles always hold a whole tile; 99 marks the padding.
    fn tiled_gray(tiles: &[Vec<u8>]) -> Vec<u8> {
        let tags = vec![
            Tag::short(tags::IMAGE_WIDTH, &[3]),
            Tag::short(tags::IMAGE_LENGTH, &[3]),
            Tag::short(tags::BITS_PER_SAMPLE, &[8]),
            Tag::short(tags::COMPRESSION, &[1]),
            Tag::short(tags::PHOTOMETRIC, &[1]),
            Tag::short(tags::SAMPLES_PER_PIXEL, &[1]),
            Tag::short(tags::TILE_WIDTH, &[2]),
            Tag::short(tags::TILE_LENGTH, &[2]),
            Tag::long(tags::TILE_OFFSETS, &vec![0; tiles.len()]),
            Tag::long(tags::TILE_BYTE_COUNTS, &vec![0; tiles.len()]),
        ];
        build(&tags, tiles)
    }

    fn gray_tiles() -> Vec<Vec<u8>> {
        vec![
            vec![1, 2, 4, 5],
            vec![3, 99, 6, 99],
            vec![7, 8, 99, 99],
            vec![9, 99, 99, 99],
        ]
    }

    #[test]
    fn decodes_tiles_with_partial_right_and_bottom_edges() {
        let object = decode(&tiled_gray(&gray_tiles())).expect("decode");
        let image = object.as_image().expect("image");
        let gray: Vec<u8> = image.buffer.data.iter().step_by(4).copied().collect();
        assert_eq!(gray, vec![1, 2, 3, 4, 5, 6, 7, 8, 9]);
    }

    #[test]
    fn tile_offset_past_input_is_truncated_data() {
        let mut bytes = tiled_gray(&gray_tiles());
        // One tile offset is out of line; point the array's last entry away.
        let base = entry_offset(&bytes, tags::TILE_OFFSETS).expect("entry");
        let array = u32::from_le_bytes(bytes[base + 8..base + 12].try_into().unwrap()) as usize;
        let past = (bytes.len() + 10) as u32;
        bytes[array + 12..array + 16].copy_from_slice(&past.to_le_bytes());
        assert!(matches!(
            decode_error(&bytes),
            Error::Corrupt("tiff: truncated data")
        ));
    }

    #[test]
    fn tile_counts_that_do_not_match_the_grid_are_corrupt() {
        for (tag, count, message) in [
            (tags::TILE_OFFSETS, 3, "tiff: tile offsets"),
            (tags::TILE_OFFSETS, 5, "tiff: tile offsets"),
            (tags::TILE_BYTE_COUNTS, 3, "tiff: tile byte counts"),
            (tags::TILE_BYTE_COUNTS, 5, "tiff: tile byte counts"),
        ] {
            let mut bytes = tiled_gray(&gray_tiles());
            patch_count(&mut bytes, tag, count);
            let error = decode_error(&bytes);
            assert!(
                matches!(error, Error::Corrupt(found) if found == message),
                "{tag} {count}: {error:?}"
            );
        }
    }

    #[test]
    fn short_tile_is_tile_too_short() {
        let mut tiles = gray_tiles();
        tiles[3].truncate(3);
        assert!(matches!(
            decode_error(&tiled_gray(&tiles)),
            Error::Corrupt("tiff: tile too short")
        ));
    }

    #[test]
    fn missing_or_zero_tile_size_is_corrupt() {
        for (tag, value) in [
            (tags::TILE_WIDTH, None),
            (tags::TILE_LENGTH, None),
            (tags::TILE_WIDTH, Some(0)),
        ] {
            let mut bytes = tiled_gray(&gray_tiles());
            match value {
                // An unknown tag number hides the entry.
                None => {
                    let base = entry_offset(&bytes, tag).expect("entry");
                    bytes[base..base + 2].copy_from_slice(&65000u16.to_le_bytes());
                }
                Some(value) => patch_value(&mut bytes, tag, value),
            }
            assert!(
                matches!(decode_error(&bytes), Error::Corrupt("tiff: tile size")),
                "{tag} {value:?}"
            );
        }
    }

    #[test]
    fn tile_size_over_limits_is_rejected() {
        // A single 60000x60000 tile covers the image, so the grid is one tile.
        let mut bytes = tiled_gray(&gray_tiles());
        patch_value(&mut bytes, tags::TILE_WIDTH, 60000);
        patch_value(&mut bytes, tags::TILE_LENGTH, 60000);
        patch_count(&mut bytes, tags::TILE_OFFSETS, 1);
        patch_count(&mut bytes, tags::TILE_BYTE_COUNTS, 1);
        let limits = Limits {
            max_dimension: 1000,
            ..Limits::default()
        };
        let error = TiffDecoder
            .decode(&bytes, &DecodeContext::new(&limits))
            .unwrap_err();
        assert!(matches!(error, Error::LimitExceeded("dimension")));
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
        let error = TiffDecoder
            .decode(&bytes, &DecodeContext::new(&limits))
            .unwrap_err();
        assert!(matches!(error, Error::LimitExceeded("pixels")));
    }

    #[test]
    fn dimension_over_max_is_rejected() {
        let bytes = build(&standard(8, 2, 2, 3, 1, 2, 1), &[Vec::new()]);
        let limits = Limits {
            max_dimension: 4,
            ..Limits::default()
        };
        let error = TiffDecoder
            .decode(&bytes, &DecodeContext::new(&limits))
            .unwrap_err();
        assert!(matches!(error, Error::LimitExceeded("dimension")));
    }

    #[test]
    fn input_over_byte_limit_is_rejected() {
        let bytes = build(&standard(2, 2, 2, 3, 1, 2, 1), &[vec![0; 12]]);
        let limits = Limits {
            max_input_bytes: 8,
            ..Limits::default()
        };
        let error = TiffDecoder
            .decode(&bytes, &DecodeContext::new(&limits))
            .unwrap_err();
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
