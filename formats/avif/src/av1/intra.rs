//! Prediction of a block from the samples around it (AV1, 7.11.2 and 7.11.5).

use super::frame::{Plane, Size};
use super::tables::{ANGLE_STEP, FILTER_TAPS, SMOOTH};

pub(super) const DC: usize = 0;
pub(super) const VERTICAL: usize = 1;
/// The last mode with a direction.
pub(super) const LAST_ANGLE: usize = 8;
const SMOOTH_BOTH: usize = 9;
const SMOOTH_DOWN: usize = 10;
const SMOOTH_ACROSS: usize = 11;
pub(super) const FROM_LUMA: usize = 13;

/// Room before the first sample of an edge.
const LEAD: usize = 16;
/// Samples above and to the left of a block, from the corner on. The longest
/// are for a width or height of 64 and as much again.
type Edge = [u16; LEAD + 128 + 16];

/// How to predict.
#[derive(Clone, Copy)]
pub(super) enum Mode {
    /// By a mode, whose angle, if it has one, is turned by some degrees.
    Plain(usize, i32),
    /// By a recursive filter.
    Filter(usize),
}

/// What is known around a block.
pub(super) struct Around {
    pub(super) has_above: bool,
    pub(super) has_left: bool,
    pub(super) has_above_right: bool,
    pub(super) has_below_left: bool,
    /// Whether edges are filtered, and whether a block above or to the left is
    /// smooth, for which the filter is stronger.
    pub(super) filters: bool,
    pub(super) is_smooth: bool,
    /// Where the coded part of the plane ends.
    pub(super) ends: [usize; 2],
}

pub(super) fn is_smooth(mode: usize) -> bool {
    (SMOOTH_BOTH..=SMOOTH_ACROSS).contains(&mode)
}

/// Predicts the block of `size` at `(x, y)`.
pub(super) fn predict(
    plane: &mut Plane,
    [x, y]: [usize; 2],
    size: Size,
    mode: Mode,
    around: &Around,
) {
    let (w, h) = (size.wide(), size.high());
    let (stride, depth) = (plane.width, plane.depth);
    let at = y * stride + x;
    let samples = &mut plane.samples;
    let middle = 1u16 << (depth - 1);

    let mut above: Edge = [0; LEAD + 144];
    let mut left: Edge = [0; LEAD + 144];
    let (row, column) = (&mut above[LEAD..][..w + h], &mut left[LEAD..][..w + h]);
    if around.has_above {
        let known = if around.has_above_right { 2 * w } else { w };
        let known = known.min(w + h).min(around.ends[0] - x);
        row[..known].copy_from_slice(&samples[at - stride..][..known]);
        let last = row[known - 1];
        row[known..].fill(last);
    } else {
        row.fill(match around.has_left {
            true => samples[at - 1],
            false => middle - 1,
        });
    }
    if around.has_left {
        let known = if around.has_below_left { 2 * h } else { h };
        let known = known.min(w + h).min(around.ends[1] - y);
        let from = samples[at - 1..].iter().step_by(stride);
        column
            .iter_mut()
            .zip(from.take(known))
            .for_each(|(to, from)| *to = *from);
        let last = column[known - 1];
        column[known..].fill(last);
    } else {
        column.fill(match around.has_above {
            true => samples[at - stride],
            false => middle + 1,
        });
    }
    let corner = match (around.has_above, around.has_left) {
        (true, true) => samples[at - stride - 1],
        (true, false) => samples[at - stride],
        (false, true) => samples[at - 1],
        (false, false) => middle,
    };
    above[LEAD - 1] = corner;
    left[LEAD - 1] = corner;

    let rows = samples[at..]
        .chunks_mut(stride)
        .map(|row| &mut row[..w])
        .take(h);
    let (mode, turn) = match mode {
        Mode::Plain(mode, turn) => (mode, turn),
        Mode::Filter(filter) => {
            return recursive(rows, filter, &above, &left, (1 << depth) - 1);
        }
    };
    if (VERTICAL..=LAST_ANGLE).contains(&mode) {
        const ANGLES: [i32; 8] = [90, 180, 45, 135, 113, 157, 203, 67];
        let angle = ANGLES[mode - VERTICAL] + turn;
        let ends = [around.ends[0] - x, around.ends[1] - y];
        return directional(
            rows, size, angle, &mut above, &mut left, around, ends, depth,
        );
    }
    let (above, left) = (&above[LEAD..][..w], &left[LEAD..][..h]);
    let (last_above, last_left) = (u32::from(above[w - 1]), u32::from(left[h - 1]));
    let across = &SMOOTH[size.w as usize - 2][..w];
    let down = &SMOOTH[size.h as usize - 2][..h];
    let mix = |weight: u8, near: u16, far: u32| {
        u32::from(weight) * u32::from(near) + (256 - u32::from(weight)) * far
    };
    match mode {
        DC => {
            let sum = |edge: &[u16]| edge.iter().map(|sample| u32::from(*sample)).sum::<u32>();
            let (sum, count) = match (around.has_above, around.has_left) {
                (true, true) => (sum(above) + sum(left), w + h),
                (true, false) => (sum(above), w),
                (false, true) => (sum(left), h),
                (false, false) => (u32::from(middle), 1),
            };
            let mean = (sum + count as u32 / 2) / count as u32;
            rows.for_each(|row| row.fill(mean as u16));
        }
        SMOOTH_BOTH => {
            for ((row, down), left) in rows.zip(down).zip(left) {
                for ((to, across), above) in row.iter_mut().zip(across).zip(above) {
                    let sum = mix(*down, *above, last_left) + mix(*across, *left, last_above);
                    *to = ((sum + 256) >> 9) as u16;
                }
            }
        }
        SMOOTH_DOWN => {
            for (row, down) in rows.zip(down) {
                for (to, above) in row.iter_mut().zip(above) {
                    *to = ((mix(*down, *above, last_left) + 128) >> 8) as u16;
                }
            }
        }
        SMOOTH_ACROSS => {
            for (row, left) in rows.zip(left) {
                for (to, across) in row.iter_mut().zip(across) {
                    *to = ((mix(*across, *left, last_above) + 128) >> 8) as u16;
                }
            }
        }
        // Whichever of the three neighbours is nearest to where a plane
        // through them would go on.
        _ => {
            let corner = i32::from(corner);
            for (row, left) in rows.zip(left) {
                let left = i32::from(*left);
                for (to, above) in row.iter_mut().zip(above) {
                    let above = i32::from(*above);
                    let from_left = (above - corner).abs();
                    let from_above = (left - corner).abs();
                    let from_corner = (above + left - 2 * corner).abs();
                    let nearest = if from_left <= from_above && from_left <= from_corner {
                        left
                    } else if from_above <= from_corner {
                        above
                    } else {
                        corner
                    };
                    *to = nearest as u16;
                }
            }
        }
    }
}

/// Each 4 by 2 samples from the seven around them, which may be predicted too.
fn recursive<'a>(
    rows: impl Iterator<Item = &'a mut [u16]>,
    filter: usize,
    above: &Edge,
    left: &Edge,
    max: i32,
) {
    // The row above, from the corner on.
    let mut last = [0; 33];
    last.copy_from_slice(&above[LEAD - 1..][..33]);
    let mut rows = rows;
    let mut y = LEAD;
    while let (Some(first), Some(second)) = (rows.next(), rows.next()) {
        let mut before = [left[y], left[y + 1]];
        let pairs = first.chunks_exact_mut(4).zip(second.chunks_exact_mut(4));
        for (at, (first, second)) in pairs.enumerate() {
            let row = &last[at * 4..][..5];
            let near = [row[0], row[1], row[2], row[3], row[4], before[0], before[1]];
            let places = first.iter_mut().chain(second.iter_mut());
            for (to, taps) in places.zip(&FILTER_TAPS[filter]) {
                let products = taps.iter().zip(near);
                let sum: i32 = products
                    .map(|(tap, near)| i32::from(*tap) * i32::from(near))
                    .sum();
                let rounded = if sum < 0 {
                    -((8 - sum) >> 4)
                } else {
                    (sum + 8) >> 4
                };
                *to = rounded.clamp(0, max) as u16;
            }
            before = [first[3], second[3]];
        }
        last[0] = left[y + 1];
        last[1..=second.len()].copy_from_slice(second);
        y += 2;
    }
}

/// Along a direction, which is given in degrees: 90 is straight down, 180 to
/// the right. `ends` is how far the plane goes on from the block.
#[allow(clippy::too_many_arguments)]
fn directional<'a>(
    rows: impl Iterator<Item = &'a mut [u16]>,
    size: Size,
    angle: i32,
    above: &mut Edge,
    left: &mut Edge,
    around: &Around,
    ends: [usize; 2],
    depth: u32,
) {
    let (w, h) = (size.wide(), size.high());
    // Whether there are samples between those of the edges.
    let mut doubled = [0, 0];
    if around.filters && angle != 90 && angle != 180 {
        if angle > 90 && angle < 180 && w + h >= 24 {
            let near = u32::from(above[LEAD]) + u32::from(left[LEAD]);
            let corner = (near * 5 + u32::from(above[LEAD - 1]) * 6 + 8) >> 4;
            above[LEAD - 1] = corner as u16;
            left[LEAD - 1] = corner as u16;
        }
        let edges = [
            (&mut *above, around.has_above, angle < 180, angle - 90, w, h),
            (&mut *left, around.has_left, angle > 90, angle - 180, h, w),
        ];
        for (at, (edge, is_known, is_used, turn, near, far)) in edges.into_iter().enumerate() {
            if !is_used {
                continue;
            }
            // The other side of the edge is used too, past the block.
            let far = match (at, angle) {
                (0, ..90) | (1, 181..) => far,
                _ => 0,
            };
            if is_known {
                let strength = strength(w + h, around.is_smooth, turn.abs());
                blur(
                    &mut edge[LEAD - 1..][..near.min(ends[at]) + far + 1],
                    strength,
                );
            }
            let limit = if around.is_smooth { 8 } else { 16 };
            if turn.abs() < 40 && w + h <= limit {
                double(edge, near + far, (1 << depth) - 1);
                doubled[at] = 1;
            }
        }
    }
    let step = |angle: i32| i32::from(ANGLE_STEP[angle as usize]);
    let [double_above, double_left] = doubled;
    // Between two samples of an edge, at `place` in 1/64 samples.
    let between = |edge: &Edge, place: i32, double: i32, further: i32| {
        let first = (LEAD as i32 + (place >> (6 - double)) + further) as usize;
        let weight = (place << double >> 1 & 31) as u32;
        let (a, b) = (u32::from(edge[first]), u32::from(edge[first + 1]));
        ((a * (32 - weight) + b * weight + 16) >> 5) as u16
    };
    match angle {
        ..90 => {
            let step = step(angle);
            let last = ((w + h - 1) << double_above) as i32;
            for (y, row) in (1..).zip(rows) {
                let place = y * step;
                let first = place >> (6 - double_above);
                for (x, to) in (0..).zip(row) {
                    let further = x << double_above;
                    *to = match first + further < last {
                        true => between(above, place, double_above, further),
                        false => above[LEAD + last as usize],
                    };
                }
            }
        }
        90 => rows.for_each(|row| row.copy_from_slice(&above[LEAD..][..w])),
        91..180 => {
            let (step_above, step_left) = (step(180 - angle), step(angle - 90));
            for (y, row) in (0..).zip(rows) {
                for (x, to) in (0..).zip(row) {
                    let place = (x << 6) - (y + 1) * step_above;
                    *to = if place >> (6 - double_above) >= -(1 << double_above) {
                        between(above, place, double_above, 0)
                    } else {
                        between(left, (y << 6) - (x + 1) * step_left, double_left, 0)
                    };
                }
            }
        }
        180 => rows
            .zip(&left[LEAD..])
            .for_each(|(row, left)| row.fill(*left)),
        _ => {
            let step = step(270 - angle);
            for (y, row) in (0..).zip(rows) {
                for (x, to) in (1..).zip(row) {
                    *to = between(left, x * step, double_left, y << double_left);
                }
            }
        }
    }
}

/// How strongly an edge is filtered: by the sum of the sides of the block, and
/// how far the direction is from straight into it.
fn strength(sides: usize, is_smooth: bool, turn: i32) -> usize {
    let limits = match (is_smooth, sides) {
        (false, ..=8) => [56, 99, 99],
        (false, ..=16) => [40, 99, 99],
        (false, ..=24) => [8, 16, 32],
        (false, ..=32) => [0, 4, 32],
        (true, ..=8) => [40, 64, 99],
        (true, ..=16) => [20, 48, 99],
        (true, ..=24) => [4, 4, 4],
        _ => [0, 0, 0],
    };
    limits.iter().filter(|limit| turn >= **limit).count()
}

/// Filters all of an edge but its first sample.
fn blur(edge: &mut [u16], strength: usize) {
    let taps = match strength {
        0 => return,
        1 => [0, 4, 8, 4, 0],
        2 => [0, 5, 6, 5, 0],
        _ => [2, 4, 4, 4, 2],
    };
    let mut before = [0; 129];
    let before = &mut before[..edge.len()];
    before.copy_from_slice(edge);
    let last = edge.len() - 1;
    for (at, to) in edge.iter_mut().enumerate().skip(1) {
        // The outermost samples are repeated.
        let near = [0, 1, 2, 3, 4].map(|tap| (at + tap).saturating_sub(2).min(last));
        let products = near.iter().zip(taps);
        let sum: u32 = products
            .map(|(near, tap)| u32::from(before[*near]) * tap)
            .sum();
        *to = ((sum + 8) >> 4) as u16;
    }
}

/// Puts a sample between each two of the first `count` after the corner, which
/// moves from one place before them to two.
fn double(edge: &mut Edge, count: usize, max: i32) {
    let mut before = [0; 19];
    before[1..count + 2].copy_from_slice(&edge[LEAD - 1..][..count + 1]);
    before[0] = before[1];
    before[count + 2] = before[count + 1];
    edge[LEAD - 2] = before[0];
    for at in 0..count {
        let [a, b, c, d] = [0, 1, 2, 3].map(|next| i32::from(before[at + next]));
        let between = (9 * (b + c) - a - d + 8) >> 4;
        edge[LEAD + 2 * at - 1] = between.clamp(0, max) as u16;
        edge[LEAD + 2 * at] = c as u16;
    }
}

/// Adds how luma differs from its mean, times `alpha` eighths, to chroma that
/// is predicted. `ends` is where luma ends that is decoded.
pub(super) fn add_luma(
    luma: &Plane,
    chroma: &mut Plane,
    [x, y]: [usize; 2],
    size: Size,
    halved: [usize; 2],
    ends: [usize; 2],
    alpha: i32,
) {
    let (w, h) = (size.wide(), size.high());
    let mut levels = [0i32; 32 * 32];
    let levels = &mut levels[..w * h];
    let shift = 3 - halved[0] - halved[1];
    for (row, levels) in levels.chunks_exact_mut(w).enumerate() {
        let from = ((y + row) << halved[1]).min(ends[1] - (1 << halved[1]));
        for (column, level) in levels.iter_mut().enumerate() {
            let at = ((x + column) << halved[0]).min(ends[0] - (1 << halved[0]));
            let rows = from..=from + halved[1];
            let sum: u32 = rows
                .flat_map(|row| &luma.samples[row * luma.width + at..][..=halved[0]])
                .map(|sample| u32::from(*sample))
                .sum();
            *level = (sum << shift) as i32;
        }
    }
    let count = size.w + size.h;
    let mean = (levels.iter().sum::<i32>() + (1 << (count - 1))) >> count;
    let max = (1 << chroma.depth) - 1;
    for (row, levels) in levels.chunks_exact(w).enumerate() {
        let samples = &mut chroma.samples[(y + row) * chroma.width + x..][..w];
        for (sample, level) in samples.iter_mut().zip(levels) {
            let more = alpha * (level - mean);
            let more = if more < 0 {
                -((32 - more) >> 6)
            } else {
                (more + 32) >> 6
            };
            *sample = (i32::from(*sample) + more).clamp(0, max) as u16;
        }
    }
}
