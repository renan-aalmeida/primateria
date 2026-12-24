//! Upscaling, and the filters that make up for what was lost (AV1, 7.16 and
//! 7.17).

use super::frame::{Plane, Unit, Units};
use super::header::Header;
use super::tables::{SELF_GUIDED, UPSCALE};

/// Makes the rows of a plane as wide as they are shown. `half` says whether they
/// have half the samples of luma.
pub(super) fn upscale(plane: &Plane, header: &Header, half: usize) -> Plane {
    const ONE: i64 = 1 << 14;
    let from = header.width.div_ceil(1 << half) as i64;
    let to = header.upscaled.div_ceil(1 << half) as i64;
    let step = (from * ONE + to / 2) / to;
    let error = to * step - from * ONE;
    let first = (-((to - from) * ONE / 2) + to / 2) / to + 128 - error / 2;
    let first = first & (ONE - 1);
    let last = plane.width as i64 - 1;
    let mut wide = Plane::new(to as usize, plane.height, plane.depth);
    let max = (1 << plane.depth) - 1;
    for y in 0..plane.height {
        let row = plane.row(y);
        for (x, to) in wide.row_mut(y).iter_mut().enumerate() {
            let at = first - ONE + x as i64 * step;
            let taps = &UPSCALE[((at & (ONE - 1)) >> 8) as usize];
            let start = (at >> 14) - 3;
            let sum: i32 = (start..)
                .zip(taps)
                .map(|(at, tap)| i32::from(row[at.clamp(0, last) as usize]) * i32::from(*tap))
                .sum();
            *to = ((sum + 64) >> 7).clamp(0, max) as u16;
        }
    }
    wide
}

/// Rows are restored in stripes of 64, which start 8 rows higher than the
/// blocks. This is where one starts.
fn stripe(number: usize, half: usize) -> usize {
    (number * 64).saturating_sub(8) >> half
}

/// The 4 rows around the start of each stripe but the first, which the stripes
/// next to it use as they are before the filter for ringing.
pub(super) fn edges(plane: &Plane, height: usize, half: usize) -> Plane {
    let starts = (1..)
        .map(|number| stripe(number, half))
        .take_while(|start| *start < height);
    let rows = starts.flat_map(|start| start - 2..start + 2);
    let rows: Vec<_> = rows.map(|y| plane.row(y.min(height - 1))).collect();
    Plane {
        width: plane.width,
        height: rows.len(),
        depth: plane.depth,
        samples: rows.concat(),
    }
}

/// Restores the units of a plane. `shift` is the power of 2 of their size, and
/// `half` says whether the plane has half the rows of luma.
pub(super) fn filter(plane: &mut Plane, edges: &Plane, units: &Units, shift: u32, half: usize) {
    let (width, height) = (plane.width, plane.height);
    let down = units.all.len() / units.across;
    let mut source = Source {
        stride: width + 6,
        samples: vec![0; (width + 6) * 70],
        depth: plane.depth,
    };
    let mut scratch = Scratch::default();
    for number in 0.. {
        let (start, next) = (stripe(number, half), stripe(number + 1, half));
        if start >= height {
            break;
        }
        let rows = next.min(height) - start;
        for (row, to) in source
            .samples
            .chunks_exact_mut(width + 6)
            .take(rows + 6)
            .enumerate()
        {
            // From 3 rows before the stripe to 3 rows after it.
            let y = (start + row).saturating_sub(3).min(height - 1);
            let from = if y < start {
                edges.row(number * 4 - 4 + (y + 2).saturating_sub(start))
            } else if y >= next {
                edges.row(number * 4 + 2 + (y - next).min(1))
            } else {
                plane.row(y)
            };
            to[..3].fill(from[0]);
            to[3..width + 3].copy_from_slice(from);
            to[width + 3..].fill(from[width - 1]);
        }
        let row = (((number * 64) >> half) >> shift).min(down - 1);
        for (at, unit) in units.all[row * units.across..][..units.across]
            .iter()
            .enumerate()
        {
            let x = at << shift;
            // The last one goes on to the edge.
            let is_last = at + 1 == units.across;
            let area = Area {
                x,
                width: if is_last { width - x } else { 1 << shift },
                height: rows,
            };
            let to = plane.samples[start * width + x..].chunks_mut(width);
            let to = to.map(|row| &mut row[..area.width]).take(rows);
            match unit {
                Unit::None => {}
                Unit::Wiener(taps) => source.wiener(&area, taps, to, &mut scratch),
                Unit::SelfGuided(set, weights) => {
                    source.self_guided(&area, SELF_GUIDED[*set], *weights, to, &mut scratch);
                }
            }
        }
    }
}

/// The part of a stripe that is in one unit.
struct Area {
    x: usize,
    width: usize,
    height: usize,
}

/// A stripe before it is restored, with 3 samples more on each side.
struct Source {
    stride: usize,
    samples: Vec<u16>,
    depth: u32,
}

/// Room for what is between the steps of the filters.
#[derive(Default)]
struct Scratch {
    lines: Vec<i16>,
    boxes: Boxes,
    sums: Vec<i32>,
}

/// For each place in an area and one more on each side: how much of a sample
/// near it stays, and what is added.
#[derive(Default)]
struct Boxes {
    keeps: Vec<u32>,
    adds: Vec<u32>,
    /// The sums of columns, and those of squares.
    columns: Vec<[u32; 2]>,
}

impl Source {
    /// Samples of a row. Both `y` and `x` start with the margin.
    fn row(&self, y: usize, x: usize, count: usize) -> &[u16] {
        &self.samples[y * self.stride + x..][..count]
    }

    /// A filter across and then one down.
    fn wiener<'a>(
        &self,
        area: &Area,
        taps: &[[i32; 3]; 2],
        to: impl Iterator<Item = &'a mut [u16]>,
        scratch: &mut Scratch,
    ) {
        // Samples of 12 bits lose more of them after the first.
        let shifts = if self.depth == 12 { [5, 9] } else { [3, 11] };
        let least = -(1 << (self.depth + 6 - shifts[0]));
        let most = (1 << (self.depth + 8 - shifts[0])) - 1 + least;
        let max = (1 << self.depth) - 1;
        let [down, across] = taps.map(|[a, b, c]| [a, b, c, 128 - 2 * (a + b + c)]);
        let width = area.width;
        let lines = &mut scratch.lines;
        lines.resize((area.height + 6) * width, 0);
        for (y, line) in lines.chunks_exact_mut(width).enumerate() {
            let from = self.row(y, area.x, width + 6);
            for (to, near) in line.iter_mut().zip(from.windows(7)) {
                let sum = even(across, |at| near[at].into());
                let sum = (sum + (1 << shifts[0] >> 1)) >> shifts[0];
                *to = sum.clamp(least, most) as i16;
            }
        }
        for (y, to) in to.enumerate() {
            let near = &lines[y * width..][..7 * width];
            let near: [&[i16]; 7] = std::array::from_fn(|at| &near[at * width..][..width]);
            for (x, to) in to.iter_mut().enumerate() {
                let sum = even(down, |at| near[at][x].into());
                *to = ((sum + (1 << shifts[1] >> 1)) >> shifts[1]).clamp(0, max) as u16;
            }
        }
    }

    /// Mixes each sample with what a larger and a smaller box around it make of
    /// it, which is nearer to the mean of the box the less samples there differ.
    fn self_guided<'a>(
        &self,
        area: &Area,
        [large, large_strength, small, small_strength]: [u8; 4],
        [large_weight, own_weight]: [i32; 2],
        to: impl Iterator<Item = &'a mut [u16]>,
        scratch: &mut Scratch,
    ) {
        let Scratch { boxes, sums, .. } = scratch;
        // In 1/16 of a sample, with weights that add up to 128.
        sums.clear();
        for y in 0..area.height {
            let row = self.row(y + 3, area.x + 3, area.width);
            sums.extend(row.iter().map(|sample| i32::from(*sample) << 11));
        }
        if large > 0 {
            boxes.fill(self, area, 2, large_strength.into());
            for (y, sums) in sums.chunks_exact_mut(area.width).enumerate() {
                let row = self.row(y + 3, area.x + 3, area.width);
                // There are boxes for every other row only.
                match y % 2 {
                    0 => boxes.mix([(y, 6, 5), (y + 2, 6, 5)], 9, row, large_weight, sums),
                    _ => boxes.mix([(y + 1, 6, 5)], 8, row, large_weight, sums),
                }
            }
        }
        if small > 0 {
            boxes.fill(self, area, 1, small_strength.into());
            let weight = 128 - large_weight - own_weight;
            for (y, sums) in sums.chunks_exact_mut(area.width).enumerate() {
                let row = self.row(y + 3, area.x + 3, area.width);
                let lines = [(y, 4, 3), (y + 1, 4, 4), (y + 2, 4, 3)];
                boxes.mix(lines, 9, row, weight, sums);
            }
        }
        let max = (1 << self.depth) - 1;
        for (to, sums) in to.zip(sums.chunks_exact(area.width)) {
            for (to, sum) in to.iter_mut().zip(sums) {
                *to = ((sum + 1024) >> 11).clamp(0, max) as u16;
            }
        }
    }
}

/// The sum of 7 samples with the weights of the first four, and the same ones
/// back again.
#[inline(always)]
fn even(taps: [i32; 4], sample: impl Fn(usize) -> i32) -> i32 {
    let pair = |at: usize| taps[at] * (sample(at) + sample(6 - at));
    pair(0) + pair(1) + pair(2) + taps[3] * sample(3)
}

impl Boxes {
    /// Looks at the samples in boxes that reach `reach` samples to each side.
    fn fill(&mut self, source: &Source, area: &Area, reach: usize, strength: u32) {
        let side = 2 * reach + 1;
        let count = (side * side) as u32;
        let divisor = count * count * strength;
        let scale = ((1 << 20) + divisor / 2) / divisor;
        let part = ((1 << 12) + count / 2) / count;
        let extra = source.depth - 8;
        let round = |value: u32, shift: u32| (value + (1 << shift >> 1)) >> shift;

        let width = area.width + 2;
        self.keeps.resize(width * (area.height + 2), 0);
        self.adds.resize(width * (area.height + 2), 0);
        let lines = self
            .keeps
            .chunks_exact_mut(width)
            .zip(self.adds.chunks_exact_mut(width));
        for (y, (keeps, adds)) in lines.enumerate().step_by(reach) {
            self.columns.clear();
            self.columns.resize(width + 2 * reach, [0; 2]);
            for y in y + 2 - reach..=y + 2 + reach {
                let row = source.row(y, area.x + 2 - reach, width + 2 * reach);
                for ([sum, squares], sample) in self.columns.iter_mut().zip(row) {
                    let sample = u32::from(*sample);
                    *sum += sample;
                    *squares += sample * sample;
                }
            }
            for ((keep, add), near) in keeps.iter_mut().zip(adds).zip(self.columns.windows(side)) {
                let [mut sum, mut squares] = [0; 2];
                for column in near {
                    sum += column[0];
                    squares += column[1];
                }
                let mean = round(sum, extra);
                let spread = (round(squares, 2 * extra) * count).saturating_sub(mean * mean);
                let spread = round(spread.saturating_mul(scale), 20);
                *keep = match spread {
                    0 => 1,
                    255.. => 256,
                    _ => ((spread << 8) + spread / 2) / (spread + 1),
                };
                *add = round((256 - *keep) * sum * part, 12);
            }
        }
    }

    /// Adds to `sums` how far samples move, by the boxes in some lines with the
    /// weights of the middle one and those beside it.
    fn mix<const N: usize>(
        &self,
        lines: [(usize, u32, u32); N],
        shift: u32,
        row: &[u16],
        weight: i32,
        sums: &mut [i32],
    ) {
        let width = row.len() + 2;
        let keeps = lines.map(|(y, ..)| &self.keeps[y * width..][..width]);
        let adds = lines.map(|(y, ..)| &self.adds[y * width..][..width]);
        for (x, (sum, sample)) in sums.iter_mut().zip(row).enumerate() {
            let weigh = |all: &[&[u32]; N]| {
                let lines = all.iter().zip(&lines);
                let sums = lines.map(|(near, (_, middle, side))| {
                    middle * near[x + 1] + side * (near[x] + near[x + 2])
                });
                sums.sum::<u32>()
            };
            let value = weigh(&keeps) * u32::from(*sample) + weigh(&adds);
            let value = (value + (1 << shift >> 1)) >> shift;
            *sum += weight * (value as i32 - (i32::from(*sample) << 4));
        }
    }
}
