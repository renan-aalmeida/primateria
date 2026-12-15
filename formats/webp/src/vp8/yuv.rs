//! YUV 4:2:0 to RGBA with "fancy" chroma upsampling.
//!
//! Matches image-webp (the test oracle): each chroma sample is
//! `(9 * nearest + 3 * horizontal + 3 * vertical + diagonal + 8) / 16`, with edges
//! clamped, and libwebp's 14-bit fixed-point BT.601 conversion.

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
