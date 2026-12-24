//! The filter that removes ringing along the edges of what a picture shows
//! (AV1, 7.15).

use super::frame::{Frame, Plane};
use super::header::{Header, Sequence};

/// A sample outside the picture.
const MISSING: i16 = i16::MAX;

pub(super) fn filter(sequence: &Sequence, header: &Header, frame: &mut Frame) {
    let Some(cdef) = &header.cdef else {
        return;
    };
    let depth = sequence.depth;
    let mut strips: Vec<_> = (0..sequence.planes)
        .map(|plane| Strip::new(frame.across * 4, sequence.halved_in(plane)))
        .collect();
    for row in (0..frame.down).step_by(2) {
        for (strip, plane) in strips.iter_mut().zip(&frame.planes) {
            strip.load(plane, row * 4, frame.down * 4);
        }
        for column in (0..frame.across).step_by(2) {
            let place = row / 16 * frame.strengths_across + column / 16;
            let Some(strength) = frame.strengths[place] else {
                continue;
            };
            let blocks = [(0, 0), (0, 1), (1, 0), (1, 1)];
            if blocks
                .iter()
                .all(|(y, x)| frame.block(row + y, column + x).is_skipped)
            {
                continue;
            }
            let strengths = cdef.strengths[usize::from(strength)];
            let mut found = (0, 0);
            if strengths.iter().any(|(along, _)| *along > 0) {
                found = strips[0].direction(column * 4, depth - 8);
            }
            for (at, plane) in frame.planes.iter_mut().enumerate() {
                let (mut along, across) = strengths[at.min(1)];
                along <<= depth - 8;
                let direction = match (along, sequence.halved, at) {
                    (0, ..) => 0,
                    // The samples of chroma are not square.
                    (_, [1, 0], 1..) => [7, 0, 2, 4, 5, 6, 6, 6][found.0],
                    _ => found.0,
                };
                if at == 0 {
                    // Weaker where there is no clear direction.
                    let contrast = (found.1 >> 6).checked_ilog2().unwrap_or(0).min(12) as i32;
                    along = match found.1 {
                        0 => 0,
                        _ => (along * (4 + contrast) + 8) >> 4,
                    };
                }
                let taps = Taps::new(
                    &strips[at],
                    [along, across << (depth - 8)],
                    cdef.damping + depth - 8 - u32::from(at > 0),
                    direction,
                    depth,
                );
                let [x, y] = sequence.halved_in(at);
                let to = [(column * 4) >> x, (row * 4) >> y];
                match x {
                    0 => taps.filter::<8>(&strips[at], plane, to),
                    _ => taps.filter::<4>(&strips[at], plane, to),
                }
            }
        }
    }
}

/// The samples of 8 rows of luma, or as many of chroma as go with them, before
/// they are filtered, with 2 more on each side.
struct Strip {
    halved: [usize; 2],
    stride: usize,
    height: usize,
    samples: Vec<i16>,
}

impl Strip {
    fn new(width: usize, halved: [usize; 2]) -> Self {
        let stride = (width >> halved[0]) + 4;
        let height = 8 >> halved[1];
        Strip {
            halved,
            stride,
            height,
            samples: vec![MISSING; stride * (height + 4)],
        }
    }

    /// Goes on with the rows from `y` on, where `y` and `end` are in luma.
    fn load(&mut self, plane: &Plane, y: usize, end: usize) {
        let (stride, height) = (self.stride, self.height);
        // The rows before are filtered already in the plane, but not here.
        self.samples
            .copy_within(height * stride..(height + 2) * stride, 0);
        let [y, end] = [y, end].map(|y| y >> self.halved[1]);
        for (row, to) in self.samples.chunks_exact_mut(stride).skip(2).enumerate() {
            let to = &mut to[2..stride - 2];
            if y + row < end {
                let from = plane.row(y + row);
                to.iter_mut()
                    .zip(from)
                    .for_each(|(to, from)| *to = *from as i16);
            } else {
                to.fill(MISSING);
            }
        }
    }

    /// The direction of the 8 by 8 samples at `x`, and how clear it is.
    fn direction(&self, x: usize, shift: u32) -> (usize, i32) {
        let mut sums = [[0; 15]; 8];
        for i in 0..8 {
            let row = &self.samples[(i + 2) * self.stride + 2 + x..][..8];
            for (j, sample) in row.iter().enumerate() {
                let sample = i32::from(sample >> shift) - 128;
                sums[0][i + j] += sample;
                sums[1][i + j / 2] += sample;
                sums[2][i] += sample;
                sums[3][3 + i - j / 2] += sample;
                sums[4][7 + i - j] += sample;
                sums[5][3 - i / 2 + j] += sample;
                sums[6][j] += sample;
                sums[7][i / 2 + j] += sample;
            }
        }
        // 840 divided by how many samples a line has.
        const WEIGHTS: [i32; 9] = [0, 840, 420, 280, 210, 168, 140, 120, 105];
        let costs: [i32; 8] = std::array::from_fn(|direction| {
            let sums = &sums[direction];
            let square = |at: usize| sums[at] * sums[at];
            match direction {
                2 | 6 => (0..8).map(square).sum::<i32>() * WEIGHTS[8],
                0 | 4 => {
                    let pairs = (0..7).map(|at| (square(at) + square(14 - at)) * WEIGHTS[at + 1]);
                    pairs.sum::<i32>() + square(7) * WEIGHTS[8]
                }
                _ => {
                    let pairs =
                        (0..3).map(|at| (square(at) + square(10 - at)) * WEIGHTS[2 * at + 2]);
                    pairs.sum::<i32>() + (3..8).map(square).sum::<i32>() * WEIGHTS[8]
                }
            }
        });
        let mut best = 0;
        for (direction, cost) in costs.iter().enumerate() {
            if *cost > costs[best] {
                best = direction;
            }
        }
        (best, (costs[best] - costs[(best + 4) & 7]) >> 10)
    }
}

/// A sample that has a part in the filter.
#[derive(Clone, Copy, Default)]
struct Tap {
    offset: isize,
    weight: i16,
    /// Up to which difference it counts in full, and how fast less from there.
    strength: i16,
    shift: u32,
}

struct Taps {
    all: [Tap; 12],
    count: usize,
}

impl Taps {
    /// With the strengths along the direction and across it.
    fn new(strip: &Strip, strengths: [i32; 2], damping: u32, direction: usize, depth: u32) -> Self {
        const STEPS: [[(isize, isize); 2]; 8] = [
            [(-1, 1), (-2, 2)],
            [(0, 1), (-1, 2)],
            [(0, 1), (0, 2)],
            [(0, 1), (1, 2)],
            [(1, 1), (2, 2)],
            [(1, 0), (2, 1)],
            [(1, 0), (2, 0)],
            [(1, 0), (2, -1)],
        ];
        let is_odd = strengths[0] >> (depth - 8) & 1 == 1;
        let along = if is_odd { [3, 3] } else { [4, 2] };
        let mut taps = Taps {
            all: [Tap::default(); 12],
            count: 0,
        };
        let lines = [(direction, 0), (direction + 2, 1), (direction + 6, 1)];
        for (direction, kind) in lines {
            // Without strength it changes nothing: the others alone never go
            // past the samples that they come from.
            let Some(log) = strengths[kind].checked_ilog2() else {
                continue;
            };
            let weights = [along, [2, 1]][kind];
            for ((down, right), weight) in STEPS[direction % 8].into_iter().zip(weights) {
                let offset = down * strip.stride as isize + right;
                for offset in [offset, -offset] {
                    taps.all[taps.count] = Tap {
                        offset,
                        weight,
                        strength: strengths[kind] as i16,
                        shift: damping.saturating_sub(log),
                    };
                    taps.count += 1;
                }
            }
        }
        taps
    }

    /// Filters `W` samples in each row of a block, 8 at once.
    fn filter<const W: usize>(&self, strip: &Strip, plane: &mut Plane, [x, y]: [usize; 2]) {
        if self.count == 0 {
            return;
        }
        let load = |at: usize| -> [i16; 8] {
            let next = if W == 8 { at + 4 } else { at + strip.stride };
            let (first, second) = (&strip.samples[at..at + 4], &strip.samples[next..next + 4]);
            std::array::from_fn(|i| if i < 4 { first[i] } else { second[i - 4] })
        };
        for row in (0..strip.height).step_by(8 / W) {
            let at = (row + 2) * strip.stride + 2 + x;
            let here = load(at);
            let (mut sum, mut low, mut high) = ([0; 8], here, here);
            for tap in &self.all[..self.count] {
                let near = load(at.wrapping_add_signed(tap.offset));
                for i in 0..8 {
                    let near = if near[i] == MISSING { here[i] } else { near[i] };
                    low[i] = low[i].min(near);
                    high[i] = high[i].max(near);
                    let step = near - here[i];
                    let size = step.abs();
                    let size = (tap.strength - (size >> tap.shift)).max(0).min(size);
                    sum[i] += tap.weight * if step < 0 { -size } else { size };
                }
            }
            for i in 0..8 {
                let change = (8 + sum[i] - i16::from(sum[i] < 0)) >> 4;
                sum[i] = (here[i] + change).clamp(low[i], high[i]);
            }
            for (row, from) in (y + row..).zip(sum.chunks_exact(W)) {
                let to = &mut plane.row_mut(row)[x..x + W];
                to.iter_mut()
                    .zip(from)
                    .for_each(|(to, from)| *to = *from as u16);
            }
        }
    }
}
