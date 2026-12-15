//! Intra prediction, RFC 6386 section 12, with libwebp's edge conventions.
//!
//! Blocks are predicted inside a workspace whose first row and column hold the
//! neighbouring pixels: 127 above the frame, 129 left of it.

pub(crate) const DC_PRED: u8 = 0;
pub(crate) const V_PRED: u8 = 1;
pub(crate) const H_PRED: u8 = 2;
pub(crate) const TM_PRED: u8 = 3;
/// Luma only: per-4x4 sub-block modes follow.
pub(crate) const B_PRED: u8 = 4;

pub(crate) const B_DC_PRED: u8 = 0;
pub(crate) const B_TM_PRED: u8 = 1;
pub(crate) const B_VE_PRED: u8 = 2;
pub(crate) const B_HE_PRED: u8 = 3;
pub(crate) const B_LD_PRED: u8 = 4;
pub(crate) const B_RD_PRED: u8 = 5;
pub(crate) const B_VR_PRED: u8 = 6;
pub(crate) const B_VL_PRED: u8 = 7;
pub(crate) const B_HD_PRED: u8 = 8;
pub(crate) const B_HU_PRED: u8 = 9;

/// Predicts the `size`x`size` block at (1, 1) of `ws` (16 for luma, 8 for chroma).
/// DC falls back to the available edge, or 128, at the frame's top and left.
pub(crate) fn predict_block(
    ws: &mut [u8],
    stride: usize,
    size: usize,
    mode: u8,
    have_top: bool,
    have_left: bool,
) {
    let top: [u8; 16] = std::array::from_fn(|x| if x < size { ws[1 + x] } else { 0 });
    let left: [u8; 16] = std::array::from_fn(|y| if y < size { ws[(y + 1) * stride] } else { 0 });
    let top_left = i32::from(ws[0]);
    let shift = size.trailing_zeros();
    let sum = |edge: &[u8]| edge.iter().map(|&p| u32::from(p)).sum::<u32>();
    let dc = match (have_top, have_left) {
        (true, true) => (sum(&top[..size]) + sum(&left[..size]) + size as u32) >> (shift + 1),
        (true, false) => (sum(&top[..size]) + (size as u32 >> 1)) >> shift,
        (false, true) => (sum(&left[..size]) + (size as u32 >> 1)) >> shift,
        (false, false) => 128,
    } as u8;
    for y in 0..size {
        let row = &mut ws[(y + 1) * stride + 1..(y + 1) * stride + 1 + size];
        for (x, pixel) in row.iter_mut().enumerate() {
            *pixel = match mode {
                V_PRED => top[x],
                H_PRED => left[y],
                TM_PRED => (i32::from(left[y]) + i32::from(top[x]) - top_left).clamp(0, 255) as u8,
                _ => dc,
            };
        }
    }
}

/// Predicts the 4x4 sub-block whose top-left pixel is `ws[pos]`.
/// `ws` must hold the top-left pixel, 8 pixels above (4 of them top-right) and 4 to the left.
pub(crate) fn predict_4x4(ws: &mut [u8], stride: usize, pos: usize, mode: u8) {
    let above = pos - stride;
    let t: [i32; 8] = std::array::from_fn(|i| i32::from(ws[above + i]));
    let l: [i32; 4] = std::array::from_fn(|i| i32::from(ws[pos + i * stride - 1]));
    let x = i32::from(ws[above - 1]);
    let [a, b, c, d, e, f, g, h] = t;
    let [i, j, k, ll] = l;
    let avg3 = |p: i32, q: i32, r: i32| ((p + 2 * q + r + 2) >> 2) as u8;
    let avg2 = |p: i32, q: i32| ((p + q + 1) >> 1) as u8;

    // Indexed [y][x].
    let out: [[u8; 4]; 4] = match mode {
        B_TM_PRED => std::array::from_fn(|y| {
            std::array::from_fn(|col| (l[y] + t[col] - x).clamp(0, 255) as u8)
        }),
        B_VE_PRED => [[avg3(x, a, b), avg3(a, b, c), avg3(b, c, d), avg3(c, d, e)]; 4],
        B_HE_PRED => [
            [avg3(x, i, j); 4],
            [avg3(i, j, k); 4],
            [avg3(j, k, ll); 4],
            [avg3(k, ll, ll); 4],
        ],
        B_LD_PRED => std::array::from_fn(|y| {
            std::array::from_fn(|col| match y + col {
                6 => avg3(g, h, h),
                s => avg3(t[s], t[s + 1], t[s + 2]),
            })
        }),
        B_RD_PRED => {
            let edge = [ll, k, j, i, x, a, b, c, d];
            std::array::from_fn(|y| {
                std::array::from_fn(|col| {
                    let s = 3 + col - y;
                    avg3(edge[s], edge[s + 1], edge[s + 2])
                })
            })
        }
        B_VR_PRED => [
            [avg2(x, a), avg2(a, b), avg2(b, c), avg2(c, d)],
            [avg3(i, x, a), avg3(x, a, b), avg3(a, b, c), avg3(b, c, d)],
            [avg3(j, i, x), avg2(x, a), avg2(a, b), avg2(b, c)],
            [avg3(k, j, i), avg3(i, x, a), avg3(x, a, b), avg3(a, b, c)],
        ],
        B_VL_PRED => [
            [avg2(a, b), avg2(b, c), avg2(c, d), avg2(d, e)],
            [avg3(a, b, c), avg3(b, c, d), avg3(c, d, e), avg3(d, e, f)],
            [avg2(b, c), avg2(c, d), avg2(d, e), avg3(e, f, g)],
            [avg3(b, c, d), avg3(c, d, e), avg3(d, e, f), avg3(f, g, h)],
        ],
        B_HD_PRED => [
            [avg2(i, x), avg3(i, x, a), avg3(x, a, b), avg3(a, b, c)],
            [avg2(j, i), avg3(j, i, x), avg2(i, x), avg3(i, x, a)],
            [avg2(k, j), avg3(k, j, i), avg2(j, i), avg3(j, i, x)],
            [avg2(ll, k), avg3(ll, k, j), avg2(k, j), avg3(k, j, i)],
        ],
        B_HU_PRED => [
            [avg2(i, j), avg3(i, j, k), avg2(j, k), avg3(j, k, ll)],
            [avg2(j, k), avg3(j, k, ll), avg2(k, ll), avg3(k, ll, ll)],
            [avg2(k, ll), avg3(k, ll, ll), ll as u8, ll as u8],
            [ll as u8; 4],
        ],
        _ => [[((a + b + c + d + i + j + k + ll + 4) >> 3) as u8; 4]; 4],
    };
    for (y, row) in out.iter().enumerate() {
        let start = pos + y * stride;
        ws[start..start + 4].copy_from_slice(row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: usize = 9; // 1 + 4 + 4 columns: left edge, block, top-right

    /// 4x4 workspace: top-left `x`, top row `top` (8 incl. top-right), left column `left`.
    fn ws4(x: u8, top: [u8; 8], left: [u8; 4]) -> [u8; S * 5] {
        let mut ws = [0u8; S * 5];
        ws[0] = x;
        ws[1..9].copy_from_slice(&top);
        for (i, l) in left.iter().enumerate() {
            ws[(i + 1) * S] = *l;
        }
        ws
    }

    fn block4(ws: &[u8]) -> [[u8; 4]; 4] {
        let mut out = [[0; 4]; 4];
        for (y, row) in out.iter_mut().enumerate() {
            row.copy_from_slice(&ws[(y + 1) * S + 1..(y + 1) * S + 5]);
        }
        out
    }

    fn predict4(mode: u8, x: u8, top: [u8; 8], left: [u8; 4]) -> [[u8; 4]; 4] {
        let mut ws = ws4(x, top, left);
        predict_4x4(&mut ws, S, S + 1, mode);
        block4(&ws)
    }

    #[test]
    fn flat_edges_predict_flat_blocks_in_every_4x4_mode() {
        for mode in 0..10 {
            assert_eq!(
                predict4(mode, 77, [77; 8], [77; 4]),
                [[77; 4]; 4],
                "mode {mode}"
            );
        }
    }

    #[test]
    fn four_by_four_modes_match_hand_computed_values() {
        let top = [0, 8, 16, 24, 32, 40, 48, 56];
        let left = [4, 12, 20, 28];
        assert_eq!(predict4(B_DC_PRED, 0, top, left), [[14; 4]; 4]);
        // VE smooths the top row with its neighbours: avg3(0, 0, 8) = 2, ...
        assert_eq!(predict4(B_VE_PRED, 0, top, left), [[2, 8, 16, 24]; 4]);
        // HE: avg3(0, 4, 12) = 5, avg3(4, 12, 20) = 12, ..., avg3(20, 28, 28) = 26.
        assert_eq!(
            predict4(B_HE_PRED, 0, top, left),
            [[5; 4], [12; 4], [20; 4], [26; 4]]
        );
        // TM: left + top - top_left, clamped.
        assert_eq!(
            predict4(B_TM_PRED, 10, [250, 0, 5, 9, 0, 0, 0, 0], [20, 0, 1, 2]),
            [
                [255, 10, 15, 19],
                [240, 0, 0, 0],
                [241, 0, 0, 0],
                [242, 0, 0, 1]
            ]
        );
        // LD runs along anti-diagonals of the top row: avg3(t[s], t[s+1], t[s+2]).
        assert_eq!(
            predict4(B_LD_PRED, 0, top, left),
            [
                [8, 16, 24, 32],
                [16, 24, 32, 40],
                [24, 32, 40, 48],
                [32, 40, 48, 54]
            ]
        );
        // HU: avg2(4, 12) = 8, avg3(4, 12, 20) = 12, ..., then the last left pixel.
        assert_eq!(
            predict4(B_HU_PRED, 0, top, left),
            [[8, 12, 16, 20], [16, 20, 24, 26], [24, 26, 28, 28], [28; 4]]
        );
    }

    #[test]
    fn diagonal_modes_follow_their_direction() {
        let top = [10, 20, 30, 40, 50, 60, 70, 80];
        let left = [110, 120, 130, 140];
        let rd = predict4(B_RD_PRED, 100, top, left);
        let vr = predict4(B_VR_PRED, 100, top, left);
        let vl = predict4(B_VL_PRED, 100, top, left);
        let hd = predict4(B_HD_PRED, 100, top, left);
        for i in 0..3 {
            for j in 0..3 {
                assert_eq!(rd[i][j], rd[i + 1][j + 1], "RD is constant down-right");
            }
        }
        assert_eq!(vr[0], [55, 15, 25, 35]); // avg2 of the top edge
        assert_eq!(vr[2][1..], vr[0][..3]); // two rows down, one column right
        assert_eq!(vl[0], [15, 25, 35, 45]);
        assert_eq!(vl[2][..3], vl[0][1..]); // two rows down, one column left
        assert_eq!(
            [hd[0][0], hd[1][0], hd[2][0], hd[3][0]],
            [105, 115, 125, 135]
        );
        assert_eq!(hd[1][2..], hd[0][..2]); // one row down, two columns right
    }

    #[test]
    fn four_by_four_prediction_stays_inside_its_block() {
        for mode in 0..10 {
            let mut ws = ws4(1, [2; 8], [3; 4]);
            ws[S + 5..].fill(200); // right of the block, below the top-right
            let before = ws;
            predict_4x4(&mut ws, S, S + 1, mode);
            for (i, (a, b)) in ws.iter().zip(before.iter()).enumerate() {
                let (x, y) = (i % S, i / S);
                if !(1..5).contains(&x) || y == 0 {
                    assert_eq!(a, b, "mode {mode} touched ({x},{y})");
                }
            }
        }
    }

    fn ws16(top: u8, left: u8) -> Vec<u8> {
        let stride = 21;
        let mut ws = vec![0u8; stride * 17];
        ws[..stride].fill(top);
        for y in 1..17 {
            ws[y * stride] = left;
        }
        ws[0] = 60;
        ws
    }

    #[test]
    fn dc_uses_only_the_available_edges() {
        for (have_top, have_left, expected) in [
            (true, true, 75),
            (true, false, 50),
            (false, true, 100),
            (false, false, 128),
        ] {
            let mut ws = ws16(50, 100);
            predict_block(&mut ws, 21, 16, DC_PRED, have_top, have_left);
            assert!(
                (1..17).all(|y| ws[y * 21 + 1..y * 21 + 17].iter().all(|&p| p == expected)),
                "top {have_top} left {have_left}"
            );
        }
    }

    #[test]
    fn chroma_dc_rounds_over_eight_pixels() {
        let mut ws = vec![0u8; 9 * 9];
        ws[1..9].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]); // 36
        for y in 1..9 {
            ws[y * 9] = 1; // 8
        }
        predict_block(&mut ws, 9, 8, DC_PRED, true, true);
        assert_eq!(ws[9 + 1], 3); // (36 + 8 + 8) >> 4
    }

    #[test]
    fn vertical_horizontal_and_truemotion_16x16() {
        let mut ws = ws16(50, 100);
        predict_block(&mut ws, 21, 16, V_PRED, true, true);
        assert_eq!(ws[16 * 21 + 16], 50);
        let mut ws = ws16(50, 100);
        predict_block(&mut ws, 21, 16, H_PRED, true, true);
        assert_eq!(ws[16 * 21 + 16], 100);
        let mut ws = ws16(250, 100);
        predict_block(&mut ws, 21, 16, TM_PRED, true, true);
        assert_eq!(ws[21 + 1], 255); // 100 + 250 - 60 clamps
    }
}
