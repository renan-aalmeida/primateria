//! RGBA to YUV 4:2:0, and back with "fancy" chroma upsampling.
//!
//! Matches image-webp (the test oracle): each chroma sample is
//! `(9 * nearest + 3 * horizontal + 3 * vertical + diagonal + 8) / 16`, with edges
//! clamped, and libwebp's 14-bit fixed-point BT.601 conversion.

use super::Frame;

/// `y` has stride `y_stride`; `u` and `v` share `uv_stride`. Output is `width * height * 4`.
pub(crate) fn to_rgba(
    planes: [&[u8]; 3],
    y_stride: usize,
    uv_stride: usize,
    width: usize,
    height: usize,
) -> Vec<u8> {
    let [y_plane, u_plane, v_plane] = planes;
    let (chroma_w, chroma_h) = (width.div_ceil(2), height.div_ceil(2));
    let mut out = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        let rows = neighbours(row, chroma_h);
        for col in 0..width {
            let cols = neighbours(col, chroma_w);
            let u = upsample(u_plane, uv_stride, rows, cols);
            let v = upsample(v_plane, uv_stride, rows, cols);
            let [r, g, b] = yuv_to_rgb(y_plane[row * y_stride + col], u, v);
            out.extend_from_slice(&[r, g, b, 255]);
        }
    }
    out
}

/// The chroma sample covering luma index `i` and its nearest other neighbour.
fn neighbours(i: usize, chroma_len: usize) -> (usize, usize) {
    let main = i / 2;
    let near = if i % 2 == 1 {
        (main + 1).min(chroma_len - 1)
    } else {
        main.saturating_sub(1)
    };
    (main, near)
}

fn upsample(plane: &[u8], stride: usize, rows: (usize, usize), cols: (usize, usize)) -> u8 {
    let at = |r: usize, c: usize| u32::from(plane[r * stride + c]);
    let sum = 9 * at(rows.0, cols.0)
        + 3 * at(rows.0, cols.1)
        + 3 * at(rows.1, cols.0)
        + at(rows.1, cols.1);
    ((sum + 8) / 16) as u8
}

fn yuv_to_rgb(y: u8, u: u8, v: u8) -> [u8; 3] {
    let mul = |value: u8, coeff: u32| ((u32::from(value) * coeff) >> 8) as i32;
    let clip = |value: i32| (value >> 6).clamp(0, 255) as u8;
    let luma = mul(y, 19077);
    [
        clip(luma + mul(v, 26149) - 14234),
        clip(luma - mul(u, 6419) - mul(v, 13320) + 8708),
        clip(luma + mul(u, 33050) - 17685),
    ]
}

/// `rgba` as planes of whole macroblocks, the last column and row repeated to fill them.
/// A chroma sample is the mean colour of its 2x2 pixels, weighted by their alpha so
/// that what is hidden does not tint what shows.
pub(crate) fn from_rgba(rgba: &[u8], width: u32, height: u32) -> Frame {
    let mb_w = width.div_ceil(16) as usize;
    let mb_h = height.div_ceil(16) as usize;
    let pixels = rgba.as_chunks::<4>().0;
    let (last_x, last_y) = (width as usize - 1, height as usize - 1);
    let at = |x: usize, y: usize| pixels[y.min(last_y) * width as usize + x.min(last_x)];
    let mut frame = Frame {
        width,
        height,
        mb_w,
        y: Vec::with_capacity(mb_w * mb_h * 256),
        u: Vec::with_capacity(mb_w * mb_h * 64),
        v: Vec::with_capacity(mb_w * mb_h * 64),
    };
    // BT.601 in studio range, 16-bit fixed point: Y is 16 to 235, U and V 16 to 240.
    let mix = |[r, g, b]: [i32; 3], [kr, kg, kb]: [i32; 3], zero: i32| {
        ((kr * r + kg * g + kb * b + (zero << 16) + (1 << 15)) >> 16) as u8
    };
    for y in 0..mb_h * 16 {
        for x in 0..mb_w * 16 {
            let [r, g, b, _] = at(x, y).map(i32::from);
            frame.y.push(mix([r, g, b], [16829, 33039, 6416], 16));
        }
    }
    for y in 0..mb_h * 8 {
        for x in 0..mb_w * 8 {
            let (mut sum, mut weights) = ([0u32; 3], 0);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let [r, g, b, a] = at(2 * x + dx, 2 * y + dy).map(u32::from);
                let weight = a.max(1);
                weights += weight;
                for (sum, value) in sum.iter_mut().zip([r, g, b]) {
                    *sum += value * weight;
                }
            }
            let mean = sum.map(|sum| ((sum + weights / 2) / weights) as i32);
            frame.u.push(mix(mean, [-9714, -19070, 28784], 128));
            frame.v.push(mix(mean, [28784, -24103, -4681], 128));
        }
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_range_grey_black_and_white() {
        assert_eq!(yuv_to_rgb(128, 128, 128), [130, 130, 130]);
        assert_eq!(yuv_to_rgb(16, 128, 128), [0, 0, 0]);
        assert_eq!(yuv_to_rgb(235, 128, 128), [255, 255, 255]);
        // BT.601 red: G = (6110 - 2256 - 12487 + 8708) >> 6 = 1.
        assert_eq!(yuv_to_rgb(82, 90, 240), [255, 1, 0]);
    }

    #[test]
    fn chroma_is_interpolated_between_samples_and_clamped_at_edges() {
        let u = [0u8, 160];
        let row: Vec<u8> = (0..4)
            .map(|col| upsample(&u, 2, neighbours(0, 1), neighbours(col, 2)))
            .collect();
        // One chroma row, so it pairs with itself: (12 * main + 4 * near + 8) / 16.
        assert_eq!(row, [0, 40, 120, 160]);
    }

    #[test]
    fn vertical_neighbour_alternates_above_and_below() {
        assert_eq!(neighbours(0, 3), (0, 0));
        assert_eq!(neighbours(1, 3), (0, 1));
        assert_eq!(neighbours(2, 3), (1, 0));
        assert_eq!(neighbours(5, 3), (2, 2)); // last odd row of an even height
    }

    #[test]
    fn output_is_rgba_with_opaque_alpha() {
        let y = [128u8; 6];
        let uv = [128u8; 4];
        let rgba = to_rgba([&y, &uv, &uv], 3, 2, 3, 2);
        assert_eq!(rgba.len(), 3 * 2 * 4);
        assert!(rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| *px == [130, 130, 130, 255]));
    }
}
