//! In-loop deblocking filter, RFC 6386 section 15.

use super::header::FilterParams;

/// Per-macroblock filter settings; `inner` also filters the edges between sub-blocks.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MbFilter {
    pub params: FilterParams,
    pub inner: bool,
}

/// Filters the whole frame in macroblock raster order. `y` has stride `mb_w * 16`,
/// `u` and `v` stride `mb_w * 8`; `info` holds one entry per macroblock.
pub(crate) fn filter_frame(
    y: &mut [u8],
    u: &mut [u8],
    v: &mut [u8],
    mb_w: usize,
    simple: bool,
    info: &[MbFilter],
) {
    if mb_w == 0 {
        return;
    }
    let (ys, uvs) = (mb_w * 16, mb_w * 8);
    for (index, mb) in info.iter().enumerate() {
        let p = &mb.params;
        if p.level == 0 {
            continue;
        }
        let (mbx, mby) = (index % mb_w, index / mb_w);
        let mb_limit = (p.level + 2) * 2 + p.interior;
        let sub_limit = p.level * 2 + p.interior;
        let y0 = mby * 16 * ys + mbx * 16;
        let uv0 = mby * 8 * uvs + mbx * 8;

        if simple {
            let edge = |y: &mut [u8], start: usize, along: usize, across: usize, limit: i32| {
                for i in 0..16 {
                    simple_segment(y, start + i * along, across, limit);
                }
            };
            if mbx > 0 {
                edge(y, y0, ys, 1, mb_limit);
            }
            if mb.inner {
                for x in [4, 8, 12] {
                    edge(y, y0 + x, ys, 1, sub_limit);
                }
            }
            if mby > 0 {
                edge(y, y0, 1, ys, mb_limit);
            }
            if mb.inner {
                for row in [4, 8, 12] {
                    edge(y, y0 + row * ys, 1, ys, sub_limit);
                }
            }
            continue;
        }

        // Normal filter: luma 16 pixels per edge, chroma 8, chroma inner edge at 4 only.
        type Segment = fn(&mut [u8], usize, usize, &FilterParams, i32);
        let mut edge = |start: (usize, usize),
                        along: (usize, usize),
                        across: (usize, usize),
                        segment: Segment,
                        limit: i32,
                        luma_only: bool| {
            for i in 0..16 {
                segment(y, start.0 + i * along.0, across.0, p, limit);
            }
            if !luma_only {
                for plane in [&mut *u, &mut *v] {
                    for i in 0..8 {
                        segment(plane, start.1 + i * along.1, across.1, p, limit);
                    }
                }
            }
        };
        if mbx > 0 {
            edge((y0, uv0), (ys, uvs), (1, 1), mb_segment, mb_limit, false);
        }
        if mb.inner {
            for x in [4, 8, 12] {
                edge(
                    (y0 + x, uv0 + 4),
                    (ys, uvs),
                    (1, 1),
                    subblock_segment,
                    sub_limit,
                    x != 4,
                );
            }
        }
        if mby > 0 {
            edge((y0, uv0), (1, 1), (ys, uvs), mb_segment, mb_limit, false);
        }
        if mb.inner {
            for row in [4, 8, 12] {
                edge(
                    (y0 + row * ys, uv0 + 4 * uvs),
                    (1, 1),
                    (ys, uvs),
                    subblock_segment,
                    sub_limit,
                    row != 4,
                );
            }
        }
    }
}

fn clamp128(v: i32) -> i32 {
    v.clamp(-128, 127)
}

/// Signed view of a pixel, as the RFC filters work around 0.
fn signed(buf: &[u8], i: usize) -> i32 {
    i32::from(buf[i]) - 128
}

fn store(buf: &mut [u8], i: usize, v: i32) {
    buf[i] = (clamp128(v) + 128) as u8;
}

/// Moves p0 and q0 towards each other; returns the adjustment applied to q0.
fn common_adjust(buf: &mut [u8], pos: usize, step: usize, use_outer_taps: bool) -> i32 {
    let (p1, p0) = (signed(buf, pos - 2 * step), signed(buf, pos - step));
    let (q0, q1) = (signed(buf, pos), signed(buf, pos + step));
    let outer = if use_outer_taps { clamp128(p1 - q1) } else { 0 };
    let a = clamp128(outer + 3 * (q0 - p0));
    let b = clamp128(a + 3) >> 3;
    let a = clamp128(a + 4) >> 3;
    store(buf, pos, q0 - a);
    store(buf, pos - step, p0 + b);
    a
}

/// Pixel `pos` is q0; p0 sits one `step` before it.
fn simple_segment(buf: &mut [u8], pos: usize, step: usize, edge_limit: i32) {
    let p1 = i32::from(buf[pos - 2 * step]);
    let p0 = i32::from(buf[pos - step]);
    let q0 = i32::from(buf[pos]);
    let q1 = i32::from(buf[pos + step]);
    if (p0 - q0).abs() * 2 + ((p1 - q1).abs() >> 1) <= edge_limit {
        common_adjust(buf, pos, step, true);
    }
}

/// p3..q3 as unsigned values.
fn taps(buf: &[u8], pos: usize, step: usize) -> [i32; 8] {
    std::array::from_fn(|i| i32::from(buf[pos + i * step - 4 * step]))
}

fn should_filter(t: &[i32; 8], interior: i32, edge_limit: i32) -> bool {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = *t;
    (p0 - q0).abs() * 2 + ((p1 - q1).abs() >> 1) <= edge_limit
        && [p3 - p2, p2 - p1, p1 - p0, q1 - q0, q2 - q1, q3 - q2]
            .iter()
            .all(|d| d.abs() <= interior)
}

fn high_edge_variance(t: &[i32; 8], threshold: i32) -> bool {
    (t[2] - t[3]).abs() > threshold || (t[5] - t[4]).abs() > threshold
}

fn subblock_segment(buf: &mut [u8], pos: usize, step: usize, p: &FilterParams, edge_limit: i32) {
    let t = taps(buf, pos, step);
    if !should_filter(&t, p.interior, edge_limit) {
        return;
    }
    let hev = high_edge_variance(&t, p.hev_threshold);
    let a = (common_adjust(buf, pos, step, hev) + 1) >> 1;
    if !hev {
        store(buf, pos + step, t[5] - 128 - a);
        store(buf, pos - 2 * step, t[2] - 128 + a);
    }
}

fn mb_segment(buf: &mut [u8], pos: usize, step: usize, p: &FilterParams, edge_limit: i32) {
    let t = taps(buf, pos, step);
    if !should_filter(&t, p.interior, edge_limit) {
        return;
    }
    if high_edge_variance(&t, p.hev_threshold) {
        common_adjust(buf, pos, step, true);
        return;
    }
    let [_, p2, p1, p0, q0, q1, q2, _] = t.map(|v| v - 128);
    let w = clamp128(clamp128(p1 - q1) + 3 * (q0 - p0));
    for (k, weight) in [27, 18, 9].into_iter().enumerate() {
        let a = clamp128((weight * w + 63) >> 7);
        let (p, q) = [(p0, q0), (p1, q1), (p2, q2)][k];
        store(buf, pos + k * step, q - a);
        store(buf, pos - (k + 1) * step, p + a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(level: i32, interior: i32, hev_threshold: i32) -> FilterParams {
        FilterParams {
            level,
            interior,
            hev_threshold,
        }
    }

    #[test]
    fn simple_filter_softens_a_step_within_the_limit() {
        let mut row = [100, 100, 120, 120];
        simple_segment(&mut row, 2, 1, 50); // 2 * 20 + 20 / 2 = 50
        assert_eq!(row, [100, 105, 115, 120]);
        let mut row = [100, 100, 120, 120];
        simple_segment(&mut row, 2, 1, 49);
        assert_eq!(row, [100, 100, 120, 120]);
    }

    #[test]
    fn macroblock_filter_spreads_a_gentle_step_over_six_pixels() {
        let mut row = [100, 100, 100, 100, 110, 110, 110, 110];
        mb_segment(&mut row, 4, 1, &params(10, 10, 2), 40);
        assert_eq!(row, [100, 101, 103, 104, 106, 107, 109, 110]);
    }

    #[test]
    fn subblock_filter_adjusts_four_pixels() {
        let mut row = [100, 100, 100, 100, 110, 110, 110, 110];
        subblock_segment(&mut row, 4, 1, &params(10, 10, 2), 40);
        assert_eq!(row, [100, 100, 102, 104, 106, 108, 110, 110]);
    }

    #[test]
    fn high_edge_variance_uses_the_outer_taps_only_on_p0_q0() {
        let mut row = [100, 100, 90, 100, 110, 110, 110, 110];
        subblock_segment(&mut row, 4, 1, &params(10, 20, 2), 60);
        assert_eq!(row, [100, 100, 90, 101, 109, 110, 110, 110]);
        let mut row = [100, 100, 90, 100, 110, 110, 110, 110];
        mb_segment(&mut row, 4, 1, &params(10, 20, 2), 60);
        assert_eq!(row, [100, 100, 90, 101, 109, 110, 110, 110]);
    }

    #[test]
    fn interior_limit_blocks_the_normal_filter() {
        let mut row = [100, 130, 100, 100, 110, 110, 110, 110]; // |p3 - p2| = 30
        mb_segment(&mut row, 4, 1, &params(10, 10, 2), 40);
        assert_eq!(row, [100, 130, 100, 100, 110, 110, 110, 110]);
    }

    /// Two macroblocks side by side: flat 100 then flat 120, one row of each plane checked.
    fn two_mbs(simple: bool, left: MbFilter, right: MbFilter) -> (Vec<u8>, Vec<u8>) {
        let mut y = vec![0u8; 32 * 16];
        let mut u = vec![0u8; 16 * 8];
        for (i, p) in y.iter_mut().enumerate() {
            *p = if i % 32 < 16 { 100 } else { 120 };
        }
        for (i, p) in u.iter_mut().enumerate() {
            *p = if i % 16 < 8 { 100 } else { 120 };
        }
        let mut v = u.clone();
        filter_frame(&mut y, &mut u, &mut v, 2, simple, &[left, right]);
        assert_eq!(u, v);
        (y[..32].to_vec(), u[..16].to_vec())
    }

    #[test]
    fn frame_filter_touches_only_macroblock_edges_with_a_level() {
        let on = MbFilter {
            params: params(20, 10, 1),
            inner: false,
        };
        let (y, u) = two_mbs(true, on, on);
        assert_ne!(y[15..17], [100, 120]);
        assert_eq!(u[7..9], [100, 120], "simple filter leaves chroma alone");
        let (y, u) = two_mbs(false, on, on);
        assert_ne!(y[15..17], [100, 120]);
        assert_ne!(u[7..9], [100, 120]);
        // The edge belongs to the right macroblock: its level decides.
        let off = MbFilter::default();
        let (y, u) = two_mbs(false, on, off);
        assert_eq!(
            (&y[13..19], &u[5..11]),
            (
                &[100, 100, 100, 120, 120, 120][..],
                &[100, 100, 100, 120, 120, 120][..]
            )
        );
    }

    #[test]
    fn inner_edges_are_filtered_only_when_asked() {
        let flat_step = |inner: bool| {
            let mut y: Vec<u8> = (0..16 * 16)
                .map(|i| if i % 16 < 4 { 100 } else { 110 })
                .collect();
            let mut u = vec![0u8; 64];
            let mut v = vec![0u8; 64];
            let info = MbFilter {
                params: params(20, 10, 1),
                inner,
            };
            filter_frame(&mut y, &mut u, &mut v, 1, false, &[info]);
            y[..8].to_vec()
        };
        assert_eq!(flat_step(false), [100, 100, 100, 100, 110, 110, 110, 110]);
        assert_ne!(flat_step(true), [100, 100, 100, 100, 110, 110, 110, 110]);
    }
}
