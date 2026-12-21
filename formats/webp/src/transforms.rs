use std::ops::Range;

use primateria_core::{Error, Result};

#[derive(Debug, Clone)]
pub(crate) struct ArgbImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

#[derive(Debug, Clone)]
pub(crate) enum Transform {
    Predictor {
        size_bits: u32,
        width: u32,
        height: u32,
        sub: ArgbImage,
    },
    CrossColor {
        size_bits: u32,
        width: u32,
        height: u32,
        sub: ArgbImage,
    },
    SubtractGreen {
        width: u32,
    },
    ColorIndexing {
        width_bits: u32,
        width: u32,
        height: u32,
        palette: Vec<u32>,
    },
}

impl Transform {
    /// Undoes this transform (palette: expands). Returns the image and the width the
    /// image had *before* this transform.
    pub(crate) fn inverse(self, mut pixels: Vec<u32>) -> Result<(Vec<u32>, u32)> {
        match self {
            Transform::Predictor {
                size_bits,
                width,
                height,
                sub,
            } => {
                predictor_inverse(&mut pixels, width, height, size_bits, &sub)?;
                Ok((pixels, width))
            }
            Transform::CrossColor {
                size_bits,
                width,
                height,
                sub,
            } => {
                cross_color_inverse(&mut pixels, width, height, size_bits, &sub)?;
                Ok((pixels, width))
            }
            Transform::SubtractGreen { width } => {
                subtract_green_inverse(&mut pixels);
                Ok((pixels, width))
            }
            Transform::ColorIndexing {
                width_bits,
                width,
                height,
                palette,
            } => {
                let encoded_width = crate::decoder::div_round_up(width, 1 << width_bits);
                let expanded =
                    palette_inverse(&pixels, encoded_width, height, width_bits, width, &palette)?;
                Ok((expanded, width))
            }
        }
    }
}

fn add_channel(a: u32, b: u32, shift: u32) -> u32 {
    (((a >> shift) & 0xff) + ((b >> shift) & 0xff)) & 0xff
}

fn average_channel(a: u32, b: u32, shift: u32) -> u32 {
    ((((a >> shift) & 0xff) + ((b >> shift) & 0xff)) / 2) & 0xff
}

fn clamp_channel(value: i32) -> u32 {
    value.clamp(0, 255) as u32
}

/// Per-channel `(a + b) & 0xff`, no carry between channels.
pub(crate) fn add_pixels(a: u32, b: u32) -> u32 {
    add_channel(a, b, 0)
        | (add_channel(a, b, 8) << 8)
        | (add_channel(a, b, 16) << 16)
        | (add_channel(a, b, 24) << 24)
}

/// Per-channel `(a - b) & 0xff`, no borrow between channels.
pub(crate) fn sub_pixels(a: u32, b: u32) -> u32 {
    // The set bits between two channels absorb the borrow of the lower one.
    let alpha_green = (0x00ff_00ff | (a & 0xff00_ff00)).wrapping_sub(b & 0xff00_ff00);
    let red_blue = (0xff00_ff00 | (a & 0x00ff_00ff)) - (b & 0x00ff_00ff);
    (alpha_green & 0xff00_ff00) | (red_blue & 0x00ff_00ff)
}

/// Per-channel `(a + b) / 2`.
pub(crate) fn average2(a: u32, b: u32) -> u32 {
    average_channel(a, b, 0)
        | (average_channel(a, b, 8) << 8)
        | (average_channel(a, b, 16) << 16)
        | (average_channel(a, b, 24) << 24)
}

/// One of the 14 predictors; `Corrupt("webp: invalid predictor mode")` for mode > 13.
#[inline(always)] // as `prediction`
pub(crate) fn predict(mode: u8, l: u32, t: u32, tl: u32, tr: u32) -> Result<u32> {
    let value = match mode {
        0 => 0xff00_0000,
        1 => l,
        2 => t,
        3 => tr,
        4 => tl,
        5 => average2(average2(l, tr), t),
        6 => average2(l, tl),
        7 => average2(l, t),
        8 => average2(tl, t),
        9 => average2(t, tr),
        10 => average2(average2(l, tl), average2(t, tr)),
        11 => select(l, t, tl),
        12 => clamp_add_subtract_full(l, t, tl),
        13 => clamp_add_subtract_half(average2(l, t), tl),
        _ => return Err(Error::Corrupt("webp: invalid predictor mode")),
    };
    Ok(value)
}

pub(crate) fn select(l: u32, t: u32, tl: u32) -> u32 {
    let mut p_l = 0i32;
    let mut p_t = 0i32;
    for shift in [0u32, 8, 16, 24] {
        let lc = ((l >> shift) & 0xff) as i32;
        let tc = ((t >> shift) & 0xff) as i32;
        let tlc = ((tl >> shift) & 0xff) as i32;
        let p = lc + tc - tlc;
        p_l += (p - lc).abs();
        p_t += (p - tc).abs();
    }
    if p_l < p_t {
        l
    } else {
        t
    }
}

pub(crate) fn clamp_add_subtract_full(l: u32, t: u32, tl: u32) -> u32 {
    let mut out = 0u32;
    for shift in [0u32, 8, 16, 24] {
        let value = ((l >> shift) & 0xff) as i32 + ((t >> shift) & 0xff) as i32
            - ((tl >> shift) & 0xff) as i32;
        out |= clamp_channel(value) << shift;
    }
    out
}

pub(crate) fn clamp_add_subtract_half(a: u32, b: u32) -> u32 {
    let mut out = 0u32;
    for shift in [0u32, 8, 16, 24] {
        let ac = ((a >> shift) & 0xff) as i32;
        let bc = ((b >> shift) & 0xff) as i32;
        out |= clamp_channel(ac + (ac - bc) / 2) << shift;
    }
    out
}

/// `((t as i8 as i32) * (c as i8 as i32)) >> 5`.
pub(crate) fn color_transform_delta(t: u8, c: u8) -> i32 {
    ((i32::from(t as i8)) * (i32::from(c as i8))) >> 5
}

fn sub_entry(
    sub: &ArgbImage,
    x: u32,
    y: u32,
    size_bits: u32,
    too_small: &'static str,
) -> Result<u32> {
    let index = (y >> size_bits) as usize * sub.width as usize + (x >> size_bits) as usize;
    sub.pixels
        .get(index)
        .copied()
        .ok_or(Error::Corrupt(too_small))
}

pub(crate) fn predictor_inverse(
    pixels: &mut [u32],
    width: u32,
    height: u32,
    size_bits: u32,
    sub: &ArgbImage,
) -> Result<()> {
    let w = width as usize;
    if w == 0 || pixels.len() != w * height as usize {
        return Err(Error::Corrupt("webp: image size mismatch"));
    }
    for y in 0..height as usize {
        for x in 0..w {
            let predicted = prediction(pixels, x, y, w, size_bits, sub)?;
            pixels[y * w + x] = add_pixels(pixels[y * w + x], predicted);
        }
    }
    Ok(())
}

/// Replaces each pixel with its difference from the prediction, in place.
pub(crate) fn predictor_forward(
    pixels: &mut [u32],
    width: u32,
    height: u32,
    size_bits: u32,
    sub: &ArgbImage,
) -> Result<()> {
    let w = width as usize;
    // Backwards: a prediction reads earlier pixels, which must still be the originals.
    for y in (0..height as usize).rev() {
        for x in (0..w).rev() {
            let predicted = prediction(pixels, x, y, w, size_bits, sub)?;
            pixels[y * w + x] = sub_pixels(pixels[y * w + x], predicted);
        }
    }
    Ok(())
}

/// The prediction for the pixel at `x`, `y` of an image `w` wide. The first row and column
/// have fixed predictors; "top right" of the last column is the current row's first pixel.
#[inline(always)] // a call per pixel makes lossless decoding about 5% slower
fn prediction(
    pixels: &[u32],
    x: usize,
    y: usize,
    w: usize,
    size_bits: u32,
    sub: &ArgbImage,
) -> Result<u32> {
    let i = y * w + x;
    match (x, y) {
        (0, 0) => Ok(0xff00_0000),
        (_, 0) => Ok(pixels[i - 1]),
        (0, _) => Ok(pixels[i - w]),
        _ => {
            let too_small = "webp: predictor image too small";
            let entry = sub_entry(sub, x as u32, y as u32, size_bits, too_small)?;
            predict(
                (entry >> 8) as u8,
                pixels[i - 1],
                pixels[i - w],
                pixels[i - w - 1],
                pixels[i - w + 1],
            )
        }
    }
}

type ResidualCost = fn(&[u32], usize, Range<usize>) -> Result<u32>;

/// `residual_cost` for each mode, so that each gets its own loop without a
/// per-pixel branch on the mode.
const RESIDUAL_COSTS: [ResidualCost; 14] = [
    residual_cost::<0>,
    residual_cost::<1>,
    residual_cost::<2>,
    residual_cost::<3>,
    residual_cost::<4>,
    residual_cost::<5>,
    residual_cost::<6>,
    residual_cost::<7>,
    residual_cost::<8>,
    residual_cost::<9>,
    residual_cost::<10>,
    residual_cost::<11>,
    residual_cost::<12>,
    residual_cost::<13>,
];

/// The sum of absolute signed residual bytes for the pixels in `range`, all in one
/// row below the first and right of the first column of an image `w` wide.
fn residual_cost<const MODE: u8>(pixels: &[u32], w: usize, range: Range<usize>) -> Result<u32> {
    let back = |distance| &pixels[range.start - distance..range.end - distance];
    let (current, left, top) = (back(0), back(1), back(w));
    let (top_left, top_right) = (back(w + 1), back(w - 1));
    let mut cost = 0;
    for i in 0..current.len() {
        let predicted = predict(MODE, left[i], top[i], top_left[i], top_right[i])?;
        for byte in sub_pixels(current[i], predicted).to_ne_bytes() {
            cost += u32::from((byte as i8).unsigned_abs());
        }
    }
    Ok(cost)
}

/// The predictor image: for each block of `1 << size_bits` pixels squared, the mode
/// with the smallest `residual_cost`; the lowest mode wins a tie.
pub(crate) fn choose_predictors(
    pixels: &[u32],
    width: u32,
    height: u32,
    size_bits: u32,
) -> Result<ArgbImage> {
    let (w, h, size) = (width as usize, height as usize, 1 << size_bits);
    let mut modes = Vec::new();
    for top in (0..h).step_by(size) {
        for left in (0..w).step_by(size) {
            let mut best = (u32::MAX, 0);
            for (mode, residual_cost) in (0u32..).zip(RESIDUAL_COSTS) {
                let mut cost = 0;
                for y in top.max(1)..(top + size).min(h) {
                    let row = y * w;
                    cost +=
                        residual_cost(pixels, w, row + left.max(1)..row + (left + size).min(w))?;
                }
                best = best.min((cost, mode));
                if cost == 0 {
                    break;
                }
            }
            modes.push(0xff00_0000 | (best.1 << 8));
        }
    }
    Ok(ArgbImage {
        width: width.div_ceil(1 << size_bits),
        height: height.div_ceil(1 << size_bits),
        pixels: modes,
    })
}

pub(crate) fn cross_color_inverse(
    pixels: &mut [u32],
    width: u32,
    height: u32,
    size_bits: u32,
    sub: &ArgbImage,
) -> Result<()> {
    let w = width as usize;
    if w == 0 || pixels.len() != w * height as usize {
        return Err(Error::Corrupt("webp: image size mismatch"));
    }
    for (i, slot) in pixels.iter_mut().enumerate() {
        let x = (i % w) as u32;
        let y = (i / w) as u32;
        let entry = sub_entry(
            sub,
            x,
            y,
            size_bits,
            "webp: color transform image too small",
        )?;
        let green_to_red = (entry & 0xff) as u8;
        let green_to_blue = ((entry >> 8) & 0xff) as u8;
        let red_to_blue = ((entry >> 16) & 0xff) as u8;

        let pixel = *slot;
        let alpha = (pixel >> 24) & 0xff;
        let red = (pixel >> 16) & 0xff;
        let green = (pixel >> 8) & 0xff;
        let blue = pixel & 0xff;

        let new_red =
            ((red as i32 + color_transform_delta(green_to_red, green as u8)) & 0xff) as u32;
        let new_blue = ((blue as i32
            + color_transform_delta(green_to_blue, green as u8)
            + color_transform_delta(red_to_blue, new_red as u8))
            & 0xff) as u32;

        *slot = (alpha << 24) | (new_red << 16) | (green << 8) | new_blue;
    }
    Ok(())
}

pub(crate) fn subtract_green_inverse(pixels: &mut [u32]) {
    for pixel in pixels.iter_mut() {
        let alpha = *pixel & 0xff00_0000;
        let green = (*pixel >> 8) & 0xff;
        let red = ((*pixel >> 16) & 0xff) + green;
        let blue = (*pixel & 0xff) + green;
        *pixel = alpha | ((red & 0xff) << 16) | (green << 8) | (blue & 0xff);
    }
}

pub(crate) fn subtract_green_forward(pixels: &mut [u32]) {
    for pixel in pixels.iter_mut() {
        let green = (*pixel >> 8) & 0xff;
        *pixel = sub_pixels(*pixel, (green << 16) | green);
    }
}

/// `pixels` is the encoded image (`encoded_width` = `div_round_up(width, 1 << width_bits)`);
/// the result is `width * height` pixels, indices `>= palette.len()` mapped to `0`.
pub(crate) fn palette_inverse(
    pixels: &[u32],
    encoded_width: u32,
    height: u32,
    width_bits: u32,
    width: u32,
    palette: &[u32],
) -> Result<Vec<u32>> {
    if pixels.len() != encoded_width as usize * height as usize {
        return Err(Error::Corrupt("webp: color indexing size mismatch"));
    }
    let pixels_per_entry = 1u32 << width_bits;
    let bits_per_index = 8 >> width_bits;
    let index_mask = (1u32 << bits_per_index) - 1;

    let total = width as usize * height as usize;
    let mut out = vec![0u32; total];
    for y in 0..height as usize {
        for xe in 0..encoded_width as usize {
            let packed = (pixels[y * encoded_width as usize + xe] >> 8) & 0xff;
            for k in 0..pixels_per_entry as usize {
                let x = xe * pixels_per_entry as usize + k;
                if x >= width as usize {
                    break;
                }
                let index = (packed >> (k * bits_per_index as usize)) & index_mask;
                out[y * width as usize + x] =
                    palette.get(index as usize).copied().unwrap_or(0x0000_0000);
            }
        }
    }
    Ok(out)
}

/// Running per-channel sum, mod 256, starting from `0x0000_0000`.
pub(crate) fn accumulate_palette(table: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(table.len());
    let mut running = 0u32;
    for &entry in table {
        running = add_pixels(running, entry);
        out.push(running);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub_image(width: u32, height: u32, pixels: Vec<u32>) -> ArgbImage {
        ArgbImage {
            width,
            height,
            pixels,
        }
    }

    #[test]
    fn average2_averages_each_channel() {
        assert_eq!(average2(0x0A0A_0A0A, 0x1414_1414), 0x0F0F_0F0F);
    }

    #[test]
    fn add_pixels_wraps_each_channel() {
        assert_eq!(add_pixels(0xFF00_FF00, 0x0201_0203), 0x0101_0103);
    }

    #[test]
    fn sub_pixels_undoes_add_pixels() {
        let (a, b) = (0xFF00_FF80, 0x0201_0281);
        assert_eq!(sub_pixels(0x0101_0101, 0x0201_0003), 0xFF00_01FE);
        assert_eq!(sub_pixels(add_pixels(a, b), b), a);
    }

    #[test]
    fn predict_modes_0_to_4_return_neighbours() {
        let l = 0x1122_3344;
        let t = 0x5566_7788;
        let tl = 0x99AA_BBCC;
        let tr = 0xDDEE_FF00;
        assert_eq!(predict(0, l, t, tl, tr).unwrap(), 0xff00_0000);
        assert_eq!(predict(1, l, t, tl, tr).unwrap(), l);
        assert_eq!(predict(2, l, t, tl, tr).unwrap(), t);
        assert_eq!(predict(3, l, t, tl, tr).unwrap(), tr);
        assert_eq!(predict(4, l, t, tl, tr).unwrap(), tl);
    }

    #[test]
    fn predict_mode_5_matches_spec() {
        let l = 0x0000_0000;
        let tr = 0x0000_0002;
        let t = 0x0000_0004;
        assert_eq!(predict(5, l, t, 0, tr).unwrap(), 0x0000_0002);
    }

    #[test]
    fn predict_rejects_mode_above_13() {
        let err = predict(14, 0, 0, 0, 0).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("webp: invalid predictor mode")
        ));
    }

    #[test]
    fn select_prefers_closer_of_left_and_top() {
        let l = 0x0A0A_0A0A;
        let t = 0x1414_1414;
        assert_eq!(select(l, t, 0x0000_0000), t);
        assert_eq!(select(l, t, 0x6464_6464), l);
    }

    #[test]
    fn clamp_add_subtract_full_clamps() {
        assert_eq!(
            clamp_add_subtract_full(0x0A0A_0A0A, 0x1414_1414, 0x6464_6464),
            0x0000_0000
        );
        assert_eq!(
            clamp_add_subtract_full(0xC8C8_C8C8, 0x3232_3232, 0x2828_2828),
            0xD2D2_D2D2
        );
        assert_eq!(
            clamp_add_subtract_full(0xC8C8_C8C8, 0xC8C8_C8C8, 0x2828_2828),
            0xFFFF_FFFF
        );
    }

    #[test]
    fn clamp_add_subtract_half_clamps_and_truncates() {
        assert_eq!(
            clamp_add_subtract_half(0x1515_1515, 0x6464_6464),
            0x0000_0000
        );
        assert_eq!(
            clamp_add_subtract_half(0x6464_6464, 0x5A5A_5A5A),
            0x6969_6969
        );
    }

    #[test]
    fn color_transform_delta_matches_fixed_point() {
        assert_eq!(color_transform_delta(0x10, 0x20), 16);
        assert_eq!(color_transform_delta(0xF0, 0x20), -16);
        assert_eq!(color_transform_delta(0x00, 0xFF), 0);
        assert_eq!(color_transform_delta(0x7F, 0x7F), 504);
    }

    #[test]
    fn subtract_green_adds_green_to_red_and_blue() {
        let mut pixels = [0xFF10_2030];
        subtract_green_inverse(&mut pixels);
        // r = 0x10 + 0x20, g untouched, b = 0x30 + 0x20.
        assert_eq!(pixels, [0xFF30_2050]);
    }

    #[test]
    fn cross_color_inverse_adds_deltas() {
        let mut pixels = [0xFF20_4060];
        let sub = sub_image(1, 1, vec![0xFF30_2010]);
        cross_color_inverse(&mut pixels, 1, 1, 0, &sub).unwrap();
        assert_eq!(pixels, [0xFF40_4000]);
    }

    #[test]
    fn predictor_inverse_handles_borders_and_top_right() {
        let mut pixels = [0u32, 1, 2, 3];
        let sub = sub_image(1, 1, vec![0x0000_0300]);
        predictor_inverse(&mut pixels, 2, 2, 2, &sub).unwrap();
        assert_eq!(pixels, [0xFF00_0000, 0xFF00_0001, 0xFF00_0002, 0xFF00_0005]);

        let mut pixels = [0u32, 1, 2, 3];
        let sub = sub_image(1, 1, vec![0x0000_0E00]);
        let err = predictor_inverse(&mut pixels, 2, 2, 2, &sub).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("webp: invalid predictor mode")
        ));
    }

    #[test]
    fn forward_transforms_round_trip_with_every_mode() {
        for (width, height) in [(1u32, 1u32), (1, 9), (9, 1), (14 * 4, 9)] {
            let original: Vec<u32> = (1..=width * height)
                .map(|i| i.wrapping_mul(0x9E37_79B9))
                .collect();
            let (sub_width, sub_height) = (width.div_ceil(4), height.div_ceil(4));
            let modes = (0..sub_width * sub_height).map(|i| (i % 14) << 8).collect();
            let sub = sub_image(sub_width, sub_height, modes);

            let mut pixels = original.clone();
            subtract_green_forward(&mut pixels);
            predictor_forward(&mut pixels, width, height, 2, &sub).unwrap();
            predictor_inverse(&mut pixels, width, height, 2, &sub).unwrap();
            subtract_green_inverse(&mut pixels);
            assert_eq!(pixels, original, "{width}x{height}");
        }
    }

    #[test]
    fn choose_predictors_picks_the_mode_that_predicts_exactly() {
        let image = |colour: fn(u32, u32) -> u32| -> Vec<u32> {
            (0..32).map(|i| colour(i % 8, i / 8)).collect()
        };
        let repeated_rows = image(|x, _| x * x * 0x0010_2030);
        let repeated_columns = image(|_, y| y * y * 0x0010_2030);
        for (pixels, top_or_left) in [
            (repeated_rows, 0xFF00_0200),
            (repeated_columns, 0xFF00_0100),
        ] {
            let sub = choose_predictors(&pixels, 8, 4, 2).unwrap();
            assert_eq!((sub.width, sub.height), (2, 1));
            assert_eq!(sub.pixels, [top_or_left; 2]);
        }
    }

    #[test]
    fn palette_inverse_unpacks_two_bit_indices() {
        let palette = vec![0xFF00_00FF, 0xFF00_FF00, 0xFFFF_0000];
        let pixels = vec![0x0000_1B00, 0x0000_0100];
        let out = palette_inverse(&pixels, 2, 1, 2, 5, &palette).unwrap();
        assert_eq!(
            out,
            vec![0, 0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0xFF00_FF00]
        );
    }

    #[test]
    fn palette_inverse_rejects_size_mismatch() {
        let palette = vec![0xFF00_00FF];
        let pixels = vec![0u32; 3];
        let err = palette_inverse(&pixels, 2, 1, 2, 5, &palette).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("webp: color indexing size mismatch")
        ));
    }

    #[test]
    fn accumulate_palette_sums_per_channel() {
        assert_eq!(
            accumulate_palette(&[0x0102_0304, 0x1020_3040]),
            vec![0x0102_0304, 0x1122_3344]
        );
        assert_eq!(
            accumulate_palette(&[0xFF00_0000, 0x0200_0000]),
            vec![0xFF00_0000, 0x0100_0000]
        );
    }
}
