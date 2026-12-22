//! The two filters over a decoded picture: deblocking, and the offsets that
//! the encoder found to bring samples closer to the original (H.265, 8.7).

use super::picture::{Frame, Offsets, Plane};
use super::slice::{chroma_qp, Slice};

/// How large a step across an edge may be, by QP.
const BETA: [i32; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18,
    20, 22, 24, 26, 28, 30, 32, 34, 36, 38, 40, 42, 44, 46, 48, 50, 52, 54, 56, 58, 60, 62, 64,
];

/// How much a sample may change, by QP.
const TC: [i32; 54] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 3,
    3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 9, 10, 11, 13, 14, 16, 18, 20, 22, 24,
];

/// `TC` at an edge between two blocks predicted within the picture.
fn most_change(qp: i32, slice: &Slice, depth: u32) -> i32 {
    TC[(qp + 2 + slice.deblocking.tc).clamp(0, 53) as usize] << (depth - 8)
}

/// Smooths the edges of blocks on the grid of 8 by 8 samples: all vertical
/// ones, then the horizontal ones. `chroma` is what the picture adds to the QP
/// of Cb and Cr.
pub(super) fn deblock(frame: &mut Frame, slices: &[Slice], chroma: [i32; 2]) {
    for (bit, across, down) in [(1, 4, 0), (2, 0, 4)] {
        for y in (0..frame.height).step_by(4) {
            for x in (0..frame.width).step_by(4) {
                if frame.edges[frame.small(x, y)] & bit == 0 {
                    continue;
                }
                let Some(slice) = frame.slice[frame.block(x, y)].map(|at| &slices[at]) else {
                    continue;
                };
                let (before, after) = (frame.cell(x - across, y - down), frame.cell(x, y));
                let qp = (i32::from(frame.qps[before]) + i32::from(frame.qps[after]) + 1) >> 1;
                let keep = [frame.exact[before], frame.exact[after]];
                let vertical = bit == 1;

                let plane = &mut frame.planes[0];
                let beta = BETA[(qp + slice.deblocking.beta).clamp(0, 51) as usize];
                let beta = beta << (plane.depth - 8);
                let tc = most_change(qp, slice, plane.depth);
                let edge = Edge::new(plane, x, y, vertical);
                edge.smooth_luma(plane, beta, tc, keep);

                if (if vertical { x } else { y }) % 16 != 0 {
                    continue;
                }
                for (plane, offset) in frame.planes[1..].iter_mut().zip(chroma) {
                    let tc = most_change(chroma_qp(qp + offset), slice, plane.depth);
                    let edge = Edge::new(plane, x / 2, y / 2, vertical);
                    edge.smooth_chroma(plane, tc, keep);
                }
            }
        }
    }
}

/// A piece of an edge: the first sample after it, how far the next sample
/// away from the edge is, and the next one along it.
struct Edge {
    at: usize,
    away: usize,
    along: usize,
}

impl Edge {
    fn new(plane: &Plane, x: usize, y: usize, vertical: bool) -> Self {
        let (away, along) = match vertical {
            true => (1, plane.width),
            false => (plane.width, 1),
        };
        Edge {
            at: y * plane.width + x,
            away,
            along,
        }
    }

    /// The four samples on each side of the edge, `line` samples along it, from
    /// the edge out.
    #[inline]
    fn samples(&self, plane: &Plane, line: usize) -> [[i32; 4]; 2] {
        let at = self.at + line * self.along;
        let sample = |at: usize| i32::from(plane.samples[at]);
        [
            std::array::from_fn(|i| sample(at - (i + 1) * self.away)),
            std::array::from_fn(|i| sample(at + i * self.away)),
        ]
    }

    fn smooth_luma(&self, plane: &mut Plane, beta: i32, tc: i32, keep: [bool; 2]) {
        let ends = [self.samples(plane, 0), self.samples(plane, 3)];
        // How far each side is from a straight line, at both ends.
        let bend = ends.map(|sides| sides.map(|[a, b, c, _]| (c - 2 * b + a).abs()));
        let total: i32 = bend.as_flattened().iter().sum();
        if total >= beta {
            return;
        }
        let strong = ends.iter().zip(&bend).all(|([p, q], bend)| {
            2 * (bend[0] + bend[1]) < beta >> 2
                && (p[3] - p[0]).abs() + (q[0] - q[3]).abs() < beta >> 3
                && (p[0] - q[0]).abs() < (5 * tc + 1) >> 1
        });
        let most_bend = (beta + (beta >> 1)) >> 3;
        let wide = [0, 1].map(|side| bend[0][side] + bend[1][side] < most_bend);
        let max = (1 << plane.depth) - 1;
        for line in 0..4 {
            let sides = self.samples(plane, line);
            let [p, q] = sides;
            let at = self.at + line * self.along;
            let place = |side: usize, i: usize| match side {
                0 => at - (i + 1) * self.away,
                _ => at + i * self.away,
            };
            if strong {
                for (side, (a, b)) in [(p, q), (q, p)].into_iter().enumerate() {
                    if keep[side] {
                        continue;
                    }
                    let new = [
                        (a[2] + 2 * a[1] + 2 * a[0] + 2 * b[0] + b[1] + 4) >> 3,
                        (a[2] + a[1] + a[0] + b[0] + 2) >> 2,
                        (2 * a[3] + 3 * a[2] + a[1] + a[0] + b[0] + 4) >> 3,
                    ];
                    for (i, new) in new.into_iter().enumerate() {
                        let new = new.clamp(a[i] - 2 * tc, a[i] + 2 * tc);
                        plane.samples[place(side, i)] = new.clamp(0, max) as u16;
                    }
                }
                continue;
            }
            let step = (9 * (q[0] - p[0]) - 3 * (q[1] - p[1]) + 8) >> 4;
            if step.abs() >= 10 * tc {
                continue;
            }
            let step = step.clamp(-tc, tc);
            for (side, (a, step)) in [(p, step), (q, -step)].into_iter().enumerate() {
                if keep[side] {
                    continue;
                }
                plane.samples[place(side, 0)] = (a[0] + step).clamp(0, max) as u16;
                if wide[side] {
                    let half = tc >> 1;
                    let step = (((a[2] + a[0] + 1) >> 1) - a[1] + step) >> 1;
                    let new = a[1] + step.clamp(-half, half);
                    plane.samples[place(side, 1)] = new.clamp(0, max) as u16;
                }
            }
        }
    }

    fn smooth_chroma(&self, plane: &mut Plane, tc: i32, keep: [bool; 2]) {
        let max = (1 << plane.depth) - 1;
        for line in 0..2 {
            let at = self.at + line * self.along;
            let sample = |at: usize| i32::from(plane.samples[at]);
            let (p0, p1) = (sample(at - self.away), sample(at - 2 * self.away));
            let (q0, q1) = (sample(at), sample(at + self.away));
            let step = ((((q0 - p0) << 2) + p1 - q1 + 4) >> 3).clamp(-tc, tc);
            if !keep[0] {
                plane.samples[at - self.away] = (p0 + step).clamp(0, max) as u16;
            }
            if !keep[1] {
                plane.samples[at] = (q0 - step).clamp(0, max) as u16;
            }
        }
    }
}

/// The steps to the first of the two neighbours that each direction compares a
/// sample with; the other is on the opposite side.
const NEIGHBOURS: [(isize, isize); 4] = [(-1, 0), (0, -1), (-1, -1), (1, -1)];

/// Adds the offsets. `across_tiles` is whether samples of other tiles count.
pub(super) fn add_offsets(frame: &mut Frame, slices: &[Slice], across_tiles: bool) {
    for index in 0..frame.planes.len() {
        if frame.offsets.iter().all(|all| all[index] == Offsets::None) {
            continue;
        }
        // The offsets look at the samples as they were before any was added.
        let before = frame.planes[index].clone();
        for block in 0..frame.offsets.len() {
            let offsets = frame.offsets[block][index];
            if offsets != Offsets::None {
                let known = neighbours(frame, slices, across_tiles, block);
                add_to_block(frame, &before, index, block, offsets, known);
            }
        }
    }
}

/// Which of the blocks around `block` may be compared with, itself in the
/// middle.
fn neighbours(frame: &Frame, slices: &[Slice], across_tiles: bool, block: usize) -> [[bool; 3]; 3] {
    let (x, y) = (block % frame.across, block / frame.across);
    std::array::from_fn(|down| {
        std::array::from_fn(|right| {
            let (x, y) = (x + right, y + down);
            if x == 0 || y == 0 || x > frame.across || y > frame.down {
                return false;
            }
            let other = (y - 1) * frame.across + x - 1;
            let (Some(slice), Some(other_slice)) = (frame.slice[block], frame.slice[other]) else {
                return false;
            };
            let same_tile = frame.tile[block] == frame.tile[other];
            (slice == other_slice || slices[slice.max(other_slice)].filter_across)
                && (same_tile || across_tiles)
        })
    })
}

fn add_to_block(
    frame: &mut Frame,
    before: &Plane,
    index: usize,
    block: usize,
    offsets: Offsets,
    known: [[bool; 3]; 3],
) {
    let shift = usize::from(index > 0);
    let size = (1 << frame.ctb) >> shift;
    let (left, top) = (block % frame.across * size, block / frame.across * size);
    let (right, bottom) = (
        (left + size).min(before.width),
        (top + size).min(before.height),
    );
    let max = (1 << before.depth) - 1;
    let add = |sample: u16, offset: i16| (i32::from(sample) + i32::from(offset)).clamp(0, max);
    for y in top..bottom {
        let row = &mut frame.planes[index].row_mut(y)[left..right];
        let same = &before.row(y)[left..right];
        match offsets {
            Offsets::None => {}
            Offsets::Band(first, offsets) => {
                for (sample, same) in row.iter_mut().zip(same) {
                    let band = (same >> (before.depth - 5)) as usize;
                    let place = band.wrapping_sub(usize::from(first)) & 31;
                    if let Some(offset) = offsets.get(place) {
                        *sample = add(*same, *offset) as u16;
                    }
                }
            }
            Offsets::Edge(direction, offsets) => {
                let (dx, dy) = NEIGHBOURS[usize::from(direction)];
                // Which row of blocks each neighbour is in.
                let blocks = |dy: isize| match dy {
                    -1 if y == top => 0,
                    1 if y + 1 == bottom => 2,
                    _ => 1,
                };
                let (first, second) = (&known[blocks(dy)], &known[blocks(-dy)]);
                let end = right - left;
                // For the first sample of the row, the last, and the others.
                let is_known = [(0, 1), (2, -1), (1, 0)].map(|(side, inwards)| {
                    let block = |dx| if dx == 0 || dx == inwards { 1 } else { side };
                    first[block(dx)] && second[block(-dx)]
                });
                let at = y * before.width + left;
                let apart = dy * before.width as isize + dx;
                for (x, out) in row.iter_mut().enumerate() {
                    let part = if x == 0 {
                        0
                    } else {
                        2 - usize::from(x + 1 == end)
                    };
                    if !is_known[part] {
                        continue;
                    }
                    let place = at + x;
                    let sample = before.samples[place];
                    let one = before.samples[place.wrapping_add_signed(apart)];
                    let other = before.samples[place.wrapping_add_signed(-apart)];
                    let sign = |other: u16| match sample.cmp(&other) {
                        std::cmp::Ordering::Less => -1,
                        std::cmp::Ordering::Equal => 0,
                        std::cmp::Ordering::Greater => 1,
                    };
                    let offset = match sign(one) + sign(other) {
                        -2 => offsets[0],
                        -1 => offsets[1],
                        1 => offsets[2],
                        2 => offsets[3],
                        _ => continue,
                    };
                    *out = add(sample, offset) as u16;
                }
            }
        }
        for x in (left..right).step_by(8 >> shift) {
            if frame.exact[frame.cell(x << shift, y << shift)] {
                let end = (x + (8 >> shift)).min(right);
                let row = &mut frame.planes[index].row_mut(y)[x..end];
                row.copy_from_slice(&before.row(y)[x..end]);
            }
        }
    }
}
