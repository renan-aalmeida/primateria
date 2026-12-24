//! The loop filter, which smooths the edges of transforms (AV1, 7.14).

use super::frame::{Block, Frame, Size};
use super::header::{Header, Sequence, ALTERED_FILTER};

/// Filters all upright edges of the picture, then all level ones. Blocks are
/// never copied here, as such a picture has no filters.
pub(super) fn filter(sequence: &Sequence, header: &Header, frame: &mut Frame) {
    if header.filter_levels[..2] == [0; 2] {
        return;
    }
    for plane in 0..sequence.planes {
        if plane > 0 && header.filter_levels[plane + 1] == 0 {
            continue;
        }
        let halved = sequence.halved_in(plane);
        // In units of 4 samples of the plane, as far as the picture goes.
        let columns = header.width.div_ceil(4 << halved[0]);
        let rows = header.height.div_ceil(4 << halved[1]);
        let edges = Edges {
            header,
            plane,
            halved,
            is_level: false,
        };
        for row in 0..rows {
            let mut last = edges.block(frame, row, 0);
            let mut column = edges.transform(&last).units_wide();
            while column < columns {
                let block = edges.block(frame, row, column);
                edges.filter(frame, [column, row], &block, &last);
                column += edges.transform(&block).units_wide();
                last = block;
            }
        }
        let edges = Edges {
            is_level: true,
            ..edges
        };
        for row in 1..rows {
            for column in 0..columns {
                let block = edges.block(frame, row, column);
                if row % edges.transform(&block).units_high() == 0 {
                    let last = edges.block(frame, row - 1, column);
                    edges.filter(frame, [column, row], &block, &last);
                }
            }
        }
    }
}

struct Edges<'a> {
    header: &'a Header,
    plane: usize,
    halved: [usize; 2],
    is_level: bool,
}

impl Edges<'_> {
    /// The block that says how 4 by 4 samples of the plane are filtered: of
    /// several small ones the last.
    fn block(&self, frame: &Frame, row: usize, column: usize) -> Block {
        let [x, y] = self.halved;
        *frame.block((row << y) + y, (column << x) + x)
    }

    fn transform(&self, block: &Block) -> Size {
        match self.plane {
            _ if self.header.lossless[usize::from(block.segment)] => Size::UNIT,
            0 => block.transform,
            _ => block.size.halved(self.halved).at_most(5),
        }
    }

    fn level(&self, block: &Block) -> i32 {
        let header = self.header;
        let kind = match self.plane {
            0 => usize::from(self.is_level),
            plane => plane + 1,
        };
        let change = match header.delta_filter {
            Some((_, true)) => block.filter_changes[kind],
            _ => block.filter_changes[0],
        };
        let mut level = (header.filter_levels[kind] + i32::from(change)).clamp(0, 63);
        if let Some(change) = header.feature(block.segment.into(), ALTERED_FILTER + kind) {
            level = (level + change).clamp(0, 63);
        }
        (level + (header.filter_offset << (level >> 5))).clamp(0, 63)
    }

    /// Filters 4 samples along the edge between `last` and `block`.
    fn filter(&self, frame: &mut Frame, [x, y]: [usize; 2], block: &Block, last: &Block) {
        let mut level = self.level(block);
        if level == 0 {
            level = self.level(last);
        }
        if level == 0 {
            return;
        }
        let sizes = [block, last].map(|block| {
            let size = self.transform(block);
            if self.is_level {
                size.h
            } else {
                size.w
            }
        });
        let size = sizes[0].min(sizes[1]);
        let shift = i32::from(self.header.sharpness > 0) + i32::from(self.header.sharpness > 4);
        let mut limit = level >> shift;
        if self.header.sharpness > 0 {
            limit = limit.min(9 - self.header.sharpness);
        }
        let limit = limit.max(1);
        let plane = &mut frame.planes[self.plane];
        let scale = plane.depth - 8;
        let limits = Limits {
            inner: limit << scale,
            edge: (2 * (level + 2) + limit) << scale,
            steep: level >> 4 << scale,
            flat: 1 << scale,
            half: 1 << (plane.depth - 1),
        };
        let (along, across) = match self.is_level {
            false => (plane.width, 1),
            true => (1, plane.width),
        };
        let start = (y * plane.width + x) * 4;
        for at in (0..4).map(|at| start + at * along) {
            let samples = &mut plane.samples[..];
            match (size, self.plane) {
                (2, _) => limits.smooth::<2, 4>(samples, at, across),
                (_, 1..) => limits.smooth::<3, 6>(samples, at, across),
                (3, _) => limits.smooth::<4, 8>(samples, at, across),
                _ => limits.smooth::<7, 14>(samples, at, across),
            }
        }
    }
}

/// How much samples may differ to be smoothed.
struct Limits {
    inner: i32,
    edge: i32,
    steep: i32,
    flat: i32,
    /// Half of the largest sample.
    half: i32,
}

impl Limits {
    /// Smooths samples on both sides of an edge before `at`: it looks at `N` on
    /// each side, `BOTH` in all.
    #[inline]
    fn smooth<const N: usize, const BOTH: usize>(
        &self,
        samples: &mut [u16],
        at: usize,
        step: usize,
    ) {
        let first = at - N * step;
        let all: [i32; BOTH] = std::array::from_fn(|i| samples[first + i * step].into());
        // Those before the edge and those after it, from the edge on.
        let p = |i: usize| all[N - 1 - i];
        let q = |i: usize| all[N + i];
        let near = N.min(4);
        let is_rough = (1..near)
            .any(|i| (p(i) - p(i - 1)).abs() > self.inner || (q(i) - q(i - 1)).abs() > self.inner);
        if is_rough || (p(0) - q(0)).abs() * 2 + (p(1) - q(1)).abs() / 2 > self.edge {
            return;
        }
        let is_flat = |from: usize, to: usize| {
            (from..to).all(|i| (p(i) - p(0)).abs() <= self.flat && (q(i) - q(0)).abs() <= self.flat)
        };
        if N == 2 || !is_flat(1, near) {
            return self.narrow([p(1), p(0), q(0), q(1)], samples, at, step);
        }
        // Of the longest filter the shorter one is a part.
        let (reach, double, shift) = match N {
            3 => (2, 1, 3),
            7 if is_flat(4, 7) => (6, 1, 4),
            _ => (3, 0, 3),
        };
        // Past its reach the last sample goes on.
        let get = |i: i32| all[(N as i32 + i.clamp(-reach - 1, reach)) as usize];
        // The sums of neighbours differ by two samples at each end.
        let mut sum: i32 = (-reach..=reach).map(|j| get(j - reach)).sum();
        for i in -reach..reach {
            let middle: i32 = (-double..=double).map(|j| get(i + j)).sum();
            let place = (at as isize + i as isize * step as isize) as usize;
            samples[place] = ((sum + middle + (1 << shift >> 1)) >> shift) as u16;
            sum += get(i + 1 + reach) - get(i - reach);
        }
    }

    /// Changes one or two samples on each side.
    fn narrow(&self, [p1, p0, q0, q1]: [i32; 4], samples: &mut [u16], at: usize, step: usize) {
        let limit = |value: i32| value.clamp(-self.half, self.half - 1);
        let is_steep = (p1 - p0).abs() > self.steep || (q1 - q0).abs() > self.steep;
        let base = if is_steep { limit(p1 - q1) } else { 0 };
        let base = limit(base + 3 * (q0 - p0));
        let after = limit(base + 4) >> 3;
        let before = limit(base + 3) >> 3;
        let max = 2 * self.half - 1;
        samples[at] = (q0 - after).clamp(0, max) as u16;
        samples[at - step] = (p0 + before).clamp(0, max) as u16;
        if !is_steep {
            let less = (after + 1) >> 1;
            samples[at + step] = (q1 - less).clamp(0, max) as u16;
            samples[at - 2 * step] = (p1 + less).clamp(0, max) as u16;
        }
    }
}
