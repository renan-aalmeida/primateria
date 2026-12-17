//! Compression dispatch and photometric expansion to RGBA.

use primateria_core::{Error, Result};

use crate::header::ByteOrder;
use crate::{deflate, lzw, packbits};

/// `UnsupportedFeature("tiff: compression")` for anything outside the accepted set.
pub(crate) fn decompress(compression: u16, input: &[u8], expected: usize) -> Result<Vec<u8>> {
    match compression {
        1 => {
            let take = input.len().min(expected);
            let capped = input
                .get(..take)
                .ok_or(Error::Corrupt("tiff: truncated data"))?;
            Ok(capped.to_vec())
        }
        5 => lzw::decode(input, expected),
        32773 => packbits::decode(input, expected),
        8 | 32946 => deflate::decode(input, expected),
        _ => Err(Error::UnsupportedFeature("tiff: compression")),
    }
}

/// `Corrupt("tiff: image too large")` when a byte count does not fit `usize`.
pub(crate) fn to_usize(value: u64) -> Result<usize> {
    let value = usize::try_from(value).map_err(|_| Error::Corrupt("tiff: image too large"))?;
    if value > isize::MAX as usize {
        return Err(Error::Corrupt("tiff: image too large"));
    }
    Ok(value)
}

/// One decoded row as 8-bit samples. 16-bit samples are read in the file's
/// byte order; a trailing odd byte is ignored. With `predictor` the horizontal
/// differences (Predictor 2) are summed across `stride` samples per pixel, in
/// the sample's own width, before 16-bit values are rounded to 8 bits as
/// `(v + 128) / 257`, which is what the `image` crate's `to_rgba8()` does.
pub(crate) fn row_samples(
    row: &[u8],
    sixteen_bit: bool,
    order: ByteOrder,
    predictor: bool,
    stride: usize,
) -> Vec<u8> {
    let (mut values, mask): (Vec<u16>, u16) = if sixteen_bit {
        let pairs = row.as_chunks::<2>().0;
        (
            pairs.iter().map(|&pair| order.read_u16(pair)).collect(),
            0xffff,
        )
    } else {
        (row.iter().map(|&byte| u16::from(byte)).collect(), 0x00ff)
    };
    if predictor {
        for index in stride..values.len() {
            values[index] = values[index].wrapping_add(values[index - stride]) & mask;
        }
    }
    values
        .into_iter()
        .map(|value| {
            if sixteen_bit {
                ((u32::from(value) + 128) / 257) as u8
            } else {
                value as u8
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Photometric {
    WhiteIsZero,
    BlackIsZero,
    Rgb,
    Palette,
}

/// YCbCr decoding parameters, TIFF 6.0 sections 20 and 21.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct YCbCr {
    /// YCbCrSubSampling: 1, 2 or 4, with `vertical <= horizontal`.
    pub horizontal: usize,
    pub vertical: usize,
    /// YCbCrCoefficients: LumaRed, LumaGreen, LumaBlue.
    pub luma: [f64; 3],
    /// ReferenceBlackWhite: the black and white codes of Y, Cb and Cr.
    pub reference: [f64; 6],
}

impl YCbCr {
    pub(crate) fn subsampled(&self) -> bool {
        (self.horizontal, self.vertical) != (1, 1)
    }

    /// Codes are expanded with ReferenceBlackWhite (CodingRange 255 for Y and
    /// 127 for Cb and Cr), then put through the inverse of the luma matrix;
    /// each channel is rounded and clamped to 0..=255.
    pub(crate) fn to_rgb(self, [y, cb, cr]: [u8; 3]) -> [u8; 3] {
        let [luma_red, luma_green, luma_blue] = self.luma;
        let [y_black, y_white, cb_black, cb_white, cr_black, cr_white] = self.reference;
        let y = (f64::from(y) - y_black) * 255.0 / (y_white - y_black);
        let cb = (f64::from(cb) - cb_black) * 127.0 / (cb_white - cb_black);
        let cr = (f64::from(cr) - cr_black) * 127.0 / (cr_white - cr_black);
        let red = cr * (2.0 - 2.0 * luma_red) + y;
        let blue = cb * (2.0 - 2.0 * luma_blue) + y;
        let green = (y - luma_blue * blue - luma_red * red) / luma_green;
        [red, green, blue].map(|value| value.round().clamp(0.0, 255.0) as u8)
    }
}

/// Spreads subsampled YCbCr data units (`horizontal * vertical` Y samples in
/// raster order, then Cb and Cr) over `pixels`, interleaved Y, Cb, Cr and
/// `columns` wide. Each chroma pair covers its whole block (nearest
/// neighbour, so YCbCrPositioning does not matter); samples that fall outside
/// `pixels`, the padding past the right or bottom edge, are dropped.
pub(crate) fn upsample_ycbcr(
    data: &[u8],
    horizontal: usize,
    vertical: usize,
    blocks_across: usize,
    columns: usize,
    pixels: &mut [u8],
) {
    let luma = horizontal * vertical;
    let blocks_across = blocks_across.max(1);
    for (index, unit) in data.chunks_exact(luma + 2).enumerate() {
        let (Some(&cb), Some(&cr)) = (unit.get(luma), unit.get(luma + 1)) else {
            continue;
        };
        let block_x = index % blocks_across * horizontal;
        let block_y = index / blocks_across * vertical;
        for (offset, &y) in unit.iter().take(luma).enumerate() {
            let x = block_x + offset % horizontal;
            if x >= columns {
                continue;
            }
            let start = (block_y + offset / horizontal)
                .checked_mul(columns)
                .and_then(|pixel| pixel.checked_add(x))
                .and_then(|pixel| pixel.checked_mul(3));
            if let Some(pixel) = start.and_then(|start| pixels.get_mut(start..start + 3)) {
                pixel.copy_from_slice(&[y, cb, cr]);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PaletteMap {
    pub red: Vec<u8>,
    pub green: Vec<u8>,
    pub blue: Vec<u8>,
}

impl PaletteMap {
    /// Exactly 768 SHORTs; each channel keeps the high byte.
    pub(crate) fn from_colormap(values: &[u16]) -> Result<Self> {
        if values.len() != 768 {
            return Err(Error::Corrupt("tiff: colormap"));
        }
        let (channels, _) = values.as_chunks::<256>();
        let to_channel =
            |values: &[u16; 256]| values.iter().map(|value| (value >> 8) as u8).collect();
        let mut channels = channels.iter();
        let red = to_channel(channels.next().ok_or(Error::Corrupt("tiff: colormap"))?);
        let green = to_channel(channels.next().ok_or(Error::Corrupt("tiff: colormap"))?);
        let blue = to_channel(channels.next().ok_or(Error::Corrupt("tiff: colormap"))?);
        Ok(PaletteMap { red, green, blue })
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn expand_row(
    row: &[u8],
    width: usize,
    photometric: Photometric,
    samples: usize,
    associated_alpha: bool,
    palette: Option<&PaletteMap>,
    out: &mut [u8],
) -> Result<()> {
    let row_len = width
        .checked_mul(samples)
        .ok_or(Error::Corrupt("tiff: image too large"))?;
    let out_len = width
        .checked_mul(4)
        .ok_or(Error::Corrupt("tiff: image too large"))?;
    if row.len() < row_len || out.len() < out_len {
        return Err(Error::Corrupt("tiff: strip too short"));
    }

    for x in 0..width {
        let start = x * samples;
        let pixel = row
            .get(start..start + samples)
            .ok_or(Error::Corrupt("tiff: strip too short"))?;
        let sample = |index: usize| -> Result<u8> {
            pixel
                .get(index)
                .copied()
                .ok_or(Error::Corrupt("tiff: strip too short"))
        };

        let (mut red, mut green, mut blue, alpha) = match photometric {
            Photometric::WhiteIsZero | Photometric::BlackIsZero => {
                let mut value = sample(0)?;
                if photometric == Photometric::WhiteIsZero {
                    value = 255 - value;
                }
                let alpha = if samples >= 2 { sample(1)? } else { 255 };
                (value, value, value, alpha)
            }
            Photometric::Rgb => {
                let red = sample(0)?;
                let green = sample(1)?;
                let blue = sample(2)?;
                let alpha = if samples >= 4 { sample(3)? } else { 255 };
                (red, green, blue, alpha)
            }
            Photometric::Palette => {
                let palette = palette.ok_or(Error::Corrupt("tiff: colormap"))?;
                let index = usize::from(sample(0)?);
                (
                    *palette
                        .red
                        .get(index)
                        .ok_or(Error::Corrupt("tiff: colormap"))?,
                    *palette
                        .green
                        .get(index)
                        .ok_or(Error::Corrupt("tiff: colormap"))?,
                    *palette
                        .blue
                        .get(index)
                        .ok_or(Error::Corrupt("tiff: colormap"))?,
                    255,
                )
            }
        };

        if associated_alpha && samples >= 2 {
            if alpha == 0 {
                red = 0;
                green = 0;
                blue = 0;
            } else {
                red = unpremultiply(red, alpha);
                green = unpremultiply(green, alpha);
                blue = unpremultiply(blue, alpha);
            }
        }

        let destination = x * 4;
        out.get_mut(destination..destination + 4)
            .ok_or(Error::Corrupt("tiff: strip too short"))?
            .copy_from_slice(&[red, green, blue, alpha]);
    }
    Ok(())
}

fn unpremultiply(channel: u8, alpha: u8) -> u8 {
    ((u32::from(channel) * 255) / u32::from(alpha)).min(255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand(row: &[u8], samples: usize, photometric: Photometric) -> Vec<u8> {
        let mut out = vec![0u8; 4];
        expand_row(row, 1, photometric, samples, false, None, &mut out).expect("expand");
        out
    }

    fn colormap() -> Vec<u16> {
        let mut values = Vec::with_capacity(768);
        for _channel in 0..3 {
            for index in 0..256u16 {
                values.push((index << 8) | (255 - index));
            }
        }
        values
    }

    #[test]
    fn black_is_zero_expands_to_gray() {
        assert_eq!(
            expand(&[7], 1, Photometric::BlackIsZero),
            vec![7, 7, 7, 255]
        );
    }

    #[test]
    fn white_is_zero_inverts_luma() {
        assert_eq!(
            expand(&[7], 1, Photometric::WhiteIsZero),
            vec![248, 248, 248, 255]
        );
    }

    #[test]
    fn rgb_expands_to_opaque_rgba() {
        assert_eq!(expand(&[1, 2, 3], 3, Photometric::Rgb), vec![1, 2, 3, 255]);
    }

    #[test]
    fn unassociated_alpha_is_copied() {
        assert_eq!(expand(&[1, 2, 3, 4], 4, Photometric::Rgb), vec![1, 2, 3, 4]);
    }

    #[test]
    fn associated_alpha_unpremultiplies() {
        let mut out = vec![0u8; 4];
        expand_row(
            &[128, 64, 255, 128],
            1,
            Photometric::Rgb,
            4,
            true,
            None,
            &mut out,
        )
        .expect("expand");
        assert_eq!(out, vec![255, 127, 255, 128]);

        let mut zero = vec![0u8; 4];
        expand_row(
            &[10, 20, 30, 0],
            1,
            Photometric::Rgb,
            4,
            true,
            None,
            &mut zero,
        )
        .expect("expand");
        assert_eq!(zero, vec![0, 0, 0, 0]);

        let mut clamped = vec![0u8; 4];
        expand_row(
            &[200, 0, 0, 10],
            1,
            Photometric::Rgb,
            4,
            true,
            None,
            &mut clamped,
        )
        .expect("expand");
        assert_eq!(clamped[0], 255);
    }

    #[test]
    fn palette_uses_the_high_colormap_byte() {
        let palette = PaletteMap::from_colormap(&colormap()).expect("palette");
        let mut out = vec![0u8; 4];
        expand_row(
            &[5],
            1,
            Photometric::Palette,
            1,
            false,
            Some(&palette),
            &mut out,
        )
        .expect("expand");
        assert_eq!(out, vec![5, 5, 5, 255]);
        let mut last = vec![0u8; 4];
        expand_row(
            &[255],
            1,
            Photometric::Palette,
            1,
            false,
            Some(&palette),
            &mut last,
        )
        .expect("expand");
        assert_eq!(last, vec![255, 255, 255, 255]);
    }

    #[test]
    fn gray_alpha_expands() {
        assert_eq!(
            expand(&[9, 3], 2, Photometric::BlackIsZero),
            vec![9, 9, 9, 3]
        );
    }

    #[test]
    fn unknown_compression_is_unsupported() {
        assert!(matches!(
            decompress(7, &[], 0),
            Err(Error::UnsupportedFeature("tiff: compression"))
        ));
    }

    #[test]
    fn deflate_codes_8_and_32946_share_the_codec() {
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&[1u8; 32], 6);
        let eight = decompress(8, &compressed, 32).expect("8");
        let adobe = decompress(32946, &compressed, 32).expect("32946");
        assert_eq!(eight, adobe);
    }

    #[test]
    fn none_compression_is_capped_at_expected() {
        assert_eq!(decompress(1, &[1, 2, 3, 4], 2).expect("capped"), vec![1, 2]);
        assert_eq!(decompress(1, &[1, 2], 4).expect("short"), vec![1, 2]);
    }

    #[test]
    fn sixteen_bit_rounding_matches_image_at_every_boundary() {
        for value in 0..=u16::MAX {
            let expected = (f64::from(value) * 255.0 / 65535.0).round() as u8;
            assert_eq!(
                row_samples(&value.to_be_bytes(), true, ByteOrder::Big, false, 1),
                vec![expected],
                "{value}"
            );
        }
        assert_eq!(
            row_samples(&[1, 2, 3], false, ByteOrder::Little, false, 1),
            [1, 2, 3]
        );
    }

    const BT601: [f64; 3] = [0.299, 0.587, 0.114];
    const FULL_RANGE: [f64; 6] = [0.0, 255.0, 128.0, 255.0, 128.0, 255.0];

    fn ycbcr(luma: [f64; 3], reference: [f64; 6]) -> YCbCr {
        YCbCr {
            horizontal: 1,
            vertical: 1,
            luma,
            reference,
        }
    }

    #[test]
    fn ycbcr_full_range_bt601_matches_hand_computed_values() {
        let convert = ycbcr(BT601, FULL_RANGE);
        assert_eq!(convert.to_rgb([128, 128, 128]), [128, 128, 128]);
        // R = 127 * 1.402 + 76 = 254.05, B = -43 * 1.772 + 76 = -0.2, G = 0.1.
        assert_eq!(convert.to_rgb([76, 85, 255]), [254, 0, 0]);
        assert_eq!(convert.to_rgb([128, 128, 160]), [173, 105, 128]);
        assert_eq!(convert.to_rgb([0, 0, 0]), [0, 135, 0]);
    }

    #[test]
    fn ycbcr_reference_black_white_rescales_codes() {
        let convert = ycbcr(BT601, [16.0, 235.0, 128.0, 240.0, 128.0, 240.0]);
        assert_eq!(convert.to_rgb([16, 128, 128]), [0, 0, 0]);
        assert_eq!(convert.to_rgb([235, 128, 128]), [255, 255, 255]);
        // Y = 110 * 255 / 219 = 128.08.
        assert_eq!(convert.to_rgb([126, 128, 128]), [128, 128, 128]);
    }

    #[test]
    fn ycbcr_coefficients_change_the_matrix() {
        let convert = ycbcr([0.2126, 0.7152, 0.0722], FULL_RANGE);
        // R = 32 * 1.5748 + 128 = 178.39, G = 80.83 / 0.7152 = 113.02.
        assert_eq!(convert.to_rgb([128, 128, 160]), [178, 113, 128]);
    }

    #[test]
    fn upsampling_spreads_each_unit_over_its_block() {
        // 4x2 pixels, 2x2 blocks: two units, Y in raster order, then Cb, Cr.
        let units = [1, 2, 5, 6, 10, 20, 3, 4, 7, 8, 30, 40];
        let mut pixels = vec![0u8; 4 * 2 * 3];
        upsample_ycbcr(&units, 2, 2, 2, 4, &mut pixels);
        assert_eq!(
            pixels,
            vec![
                1, 10, 20, 2, 10, 20, 3, 30, 40, 4, 30, 40, //
                5, 10, 20, 6, 10, 20, 7, 30, 40, 8, 30, 40,
            ]
        );
        // Units past the visible area are dropped, not wrapped.
        let mut clipped = vec![0u8; 2 * 3];
        upsample_ycbcr(&units, 2, 2, 2, 2, &mut clipped);
        assert_eq!(clipped, vec![1, 10, 20, 2, 10, 20]);
    }

    #[test]
    fn to_usize_rejects_overflow() {
        assert!(matches!(
            to_usize(u64::MAX),
            Err(Error::Corrupt("tiff: image too large"))
        ));
        assert_eq!(to_usize(42).expect("fits"), 42);
    }
}
