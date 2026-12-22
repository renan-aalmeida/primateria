//! Prediction of a block from the samples around it (H.265, 8.4.4.2).

use std::ops::Range;

use super::picture::Plane;

pub(super) const PLANAR: u8 = 0;
pub(super) const DC: u8 = 1;
/// Straight from the left, and from above.
pub(super) const HORIZONTAL: u8 = 10;
pub(super) const VERTICAL: u8 = 26;

/// How far each direction from 2 to 34 moves in 32 samples.
const ANGLES: [i32; 33] = [
    32, 26, 21, 17, 13, 9, 5, 2, 0, -2, -5, -9, -13, -17, -21, -26, -32, -26, -21, -17, -13, -9,
    -5, -2, 0, 2, 5, 9, 13, 17, 21, 26, 32,
];

/// 8192 over the angle, for the directions from 11 to 25.
const INVERSE_ANGLES: [i32; 15] = [
    -4096, -1638, -910, -630, -482, -390, -315, -256, -315, -390, -482, -630, -910, -1638, -4096,
];

/// Which samples around a block are there. The left side counts from the
/// block's top down, the upper side from its left to the right; the corner is
/// apart. Both sides are twice the block's.
pub(super) struct Around {
    pub(super) left: usize,
    pub(super) corner: bool,
    /// Not always from the start: that may be of an earlier slice.
    pub(super) above: Range<usize>,
}

/// What of the block is on both sides of it, after the corner they share.
type Side = [i32; 65];

/// How a block is predicted.
pub(super) struct Prediction {
    pub(super) mode: u8,
    /// Luma has its edges smoothed.
    pub(super) luma: bool,
    /// Whether smooth sides of blocks of 32 become straight lines.
    pub(super) strong: bool,
}

/// Predicts the block at `(x, y)` with sides of `side` samples.
pub(super) fn predict(
    plane: &mut Plane,
    (x, y): (usize, usize),
    side: usize,
    around: Around,
    prediction: &Prediction,
) {
    let mode = prediction.mode;
    let (mut left, mut above) = sides(plane, x, y, side, around);
    if prediction.luma && side > 4 && mode != DC {
        let off_axis = mode.abs_diff(VERTICAL).min(mode.abs_diff(HORIZONTAL));
        let most = match side {
            8 => 7,
            16 => 1,
            _ => 0,
        };
        if off_axis > most {
            smooth(&mut left, &mut above, side, prediction.strong, plane.depth);
        }
    }
    let max = (1 << plane.depth) - 1;
    let edges = prediction.luma && side < 32;
    match mode {
        PLANAR => {
            let shift = side.ilog2() + 1;
            let (right, bottom) = (above[side + 1], left[side + 1]);
            for row in 0..side {
                let start = left[row + 1];
                let down = row as i32 + 1;
                let samples = &mut plane.row_mut(y + row)[x..x + side];
                for (column, sample) in samples.iter_mut().enumerate() {
                    let across = column as i32 + 1;
                    let side = side as i32;
                    let sum = (side - across) * start
                        + across * right
                        + (side - down) * above[column + 1]
                        + down * bottom;
                    *sample = ((sum + side) >> shift) as u16;
                }
            }
        }
        DC => {
            let sum: i32 = left[1..=side].iter().chain(&above[1..=side]).sum();
            let mean = (sum + side as i32) >> (side.ilog2() + 1);
            for row in 0..side {
                plane.row_mut(y + row)[x..x + side].fill(mean as u16);
            }
            if edges {
                let samples = &mut plane.row_mut(y)[x..x + side];
                for (sample, above) in samples.iter_mut().zip(&above[1..]) {
                    *sample = ((above + 3 * mean + 2) >> 2) as u16;
                }
                samples[0] = ((left[1] + 2 * mean + above[1] + 2) >> 2) as u16;
                for row in 1..side {
                    plane.row_mut(y + row)[x] = ((left[row + 1] + 3 * mean + 2) >> 2) as u16;
                }
            }
        }
        // Down or up from the upper side.
        18.. => {
            let reference = reference(mode, side, &above, &left);
            for row in 0..side {
                let samples = &mut plane.row_mut(y + row)[x..x + side];
                line(samples, &reference, row, mode);
            }
            if mode == VERTICAL && edges {
                for row in 0..side {
                    let sample = above[1] + ((left[row + 1] - left[0]) >> 1);
                    plane.row_mut(y + row)[x] = sample.clamp(0, max) as u16;
                }
            }
        }
        // The same from the left side, in columns.
        _ => {
            let reference = reference(mode, side, &left, &above);
            let mut columns = [0; 32 * 32];
            for (column, samples) in columns.chunks_exact_mut(side).take(side).enumerate() {
                line(samples, &reference, column, mode);
            }
            for row in 0..side {
                let samples = &mut plane.row_mut(y + row)[x..x + side];
                for (column, sample) in samples.iter_mut().enumerate() {
                    *sample = columns[column * side + row];
                }
            }
            if mode == HORIZONTAL && edges {
                let samples = &mut plane.row_mut(y)[x..x + side];
                for (sample, above_it) in samples.iter_mut().zip(&above[1..]) {
                    *sample = (left[1] + ((above_it - above[0]) >> 1)).clamp(0, max) as u16;
                }
            }
        }
    }
}

/// The left and the upper side, with what is not there filled from what is
/// next to it, starting at the bottom left.
fn sides(plane: &Plane, x: usize, y: usize, side: usize, around: Around) -> (Side, Side) {
    let mut left = [0; 65];
    let mut above = [0; 65];
    for (row, sample) in left[1..=around.left].iter_mut().enumerate() {
        *sample = i32::from(plane.samples[(y + row) * plane.width + x - 1]);
    }
    if around.corner {
        left[0] = i32::from(plane.samples[(y - 1) * plane.width + x - 1]);
    }
    let Range { start, end } = around.above;
    if start < end {
        let row = &plane.row(y - 1)[x + start..x + end];
        for (sample, value) in above[1 + start..].iter_mut().zip(row) {
            *sample = i32::from(*value);
        }
    }
    let first = if around.left > 0 {
        left[around.left]
    } else if around.corner {
        left[0]
    } else if start < end {
        above[1 + start]
    } else {
        1 << (plane.depth - 1)
    };
    left[around.left + 1..=2 * side].fill(first);
    if !around.corner {
        left[0] = left[1];
    }
    above[..=start].fill(left[0]);
    let last = above[end];
    above[end + 1..=2 * side].fill(last);
    (left, above)
}

fn smooth(left: &mut Side, above: &mut Side, side: usize, strong: bool, depth: u32) {
    let corner = left[0];
    let end = 2 * side;
    let straight = |line: &Side| (corner + line[end] - 2 * line[side]).abs() < 1 << (depth - 5);
    if strong && side == 32 && straight(left) && straight(above) {
        for line in [left, above] {
            let last = line[end];
            for (at, sample) in line[..end].iter_mut().enumerate() {
                *sample = ((64 - at as i32) * corner + at as i32 * last + 32) >> 6;
            }
        }
        return;
    }
    let new_corner = (left[1] + 2 * corner + above[1] + 2) >> 2;
    for line in [left, above] {
        let mut before = corner;
        for at in 1..end {
            let sample = line[at];
            line[at] = (before + 2 * sample + line[at + 1] + 2) >> 2;
            before = sample;
        }
        line[0] = new_corner;
    }
}

/// The samples that a direction runs over, from 32 before the corner: those of
/// the side it comes from, and before them those it meets of the other side.
fn reference(mode: u8, side: usize, main: &Side, other: &Side) -> [i32; 98] {
    let mut reference = [0; 98];
    reference[32..97].copy_from_slice(main);
    let angle = ANGLES[usize::from(mode) - 2];
    let before = -(side as i32 * angle) >> 5;
    if angle < 0 {
        let inverse = INVERSE_ANGLES[usize::from(mode) - 11];
        for at in 1..=before {
            let place = (128 - at * inverse) >> 8;
            reference[(32 - at) as usize] = other[place as usize];
        }
    }
    reference
}

/// The line of samples `row` lines away from the side it comes from, which is
/// not counted.
fn line(samples: &mut [u16], reference: &[i32; 98], row: usize, mode: u8) {
    let moved = (row as i32 + 1) * ANGLES[usize::from(mode) - 2];
    let (whole, part) = (moved >> 5, moved & 31);
    let from = &reference[(33 + whole) as usize..];
    for (sample, pair) in samples.iter_mut().zip(from.windows(2)) {
        *sample = (((32 - part) * pair[0] + part * pair[1] + 16) >> 5) as u16;
    }
}
