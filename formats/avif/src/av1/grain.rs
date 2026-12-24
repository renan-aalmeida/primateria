//! Film grain, which is made anew after decoding (AV1, 7.18.3).

use super::frame::Plane;
use super::header::{Grain, Sequence};
use super::tables::GAUSSIAN;

/// Adds grain to all planes.
pub(super) fn add(grain: &Grain, sequence: &Sequence, planes: &mut [Plane]) {
    let luma = Pattern::new(grain, sequence, 0, None);
    // Luma is last, as the grain of chroma depends on what it was without.
    for at in (0..planes.len()).rev() {
        let is_as_luma = at > 0 && grain.chroma_from_luma;
        let points = &grain.points[if is_as_luma { 0 } else { at }];
        // As luma without grain, chroma has none either, but stays in range.
        if points.is_empty() && !is_as_luma {
            continue;
        }
        let chroma;
        let pattern = match at {
            0 => &luma,
            _ => {
                chroma = Pattern::new(grain, sequence, at, Some(&luma));
                &chroma
            }
        };
        let strengths = strengths(points);
        let (first, others) = planes.split_at_mut(1);
        let (plane, luma) = match at {
            0 => (&mut first[0], None),
            _ => (&mut others[at - 1], Some(&first[0])),
        };
        pattern.add(grain, sequence, at, &strengths, plane, luma);
    }
}

/// How strong grain is for each brightness, from lines between points.
fn strengths(points: &[(u8, u8)]) -> [i32; 257] {
    let points: Vec<_> = points
        .iter()
        .map(|(x, y)| (usize::from(*x), i32::from(*y)))
        .collect();
    let Some((_, first)) = points.first() else {
        return [0; 257];
    };
    let mut all = [*first; 257];
    for pair in points.windows(2) {
        let [(from, start), (to, end)] = [pair[0], pair[1]];
        let across = (to - from) as i32;
        let step = (end - start) * ((65536 + (across >> 1)) / across);
        for (x, strength) in all[from..to].iter_mut().enumerate() {
            *strength = start + ((x as i32 * step + 32768) >> 16);
        }
    }
    let (from, last) = points[points.len() - 1];
    all[from..].fill(last);
    all
}

/// Numbers that look random, but are the same in each decoder.
struct Random(u16);

impl Random {
    fn bits(&mut self, count: u32) -> usize {
        let last = self.0;
        let bit = (last ^ last >> 1 ^ last >> 3 ^ last >> 12) & 1;
        self.0 = last >> 1 | bit << 15;
        usize::from(self.0 >> (16 - count))
    }
}

fn round(value: i32, shift: u32) -> i32 {
    (value + (1 << shift >> 1)) >> shift
}

/// The grain that blocks of a plane take theirs from.
struct Pattern {
    halved: [usize; 2],
    width: usize,
    samples: Vec<i32>,
    /// Values are not lower than its negative, and lower than it.
    limit: i32,
}

impl Pattern {
    fn new(grain: &Grain, sequence: &Sequence, plane: usize, luma: Option<&Pattern>) -> Self {
        let halved = sequence.halved_in(plane);
        let width = if halved[0] == 1 { 44 } else { 82 };
        let height = if halved[1] == 1 { 38 } else { 73 };
        let mut random = Random(grain.seed ^ [0, 0xb524, 0x49d8][plane]);
        let shift = 12 - sequence.depth + grain.scale_shift;
        let noise = (0..width * height).map(|_| round(GAUSSIAN[random.bits(11)].into(), shift));
        let mut pattern = Pattern {
            halved,
            width,
            samples: noise.collect(),
            limit: 128 << (sequence.depth - 8),
        };
        // Each sample then takes a part of those before it, and of luma.
        let lag = grain.lag as isize;
        let near = (-lag..=0).flat_map(|y| (-lag..=lag).map(move |x| y * width as isize + x));
        let near = near.take_while(|offset| *offset != 0);
        let near: Vec<_> = near.zip(&grain.coefficients[plane]).collect();
        let luma = luma.zip(grain.coefficients[plane].get(near.len()));
        for y in 3..height {
            for x in 3..width - 3 {
                let at = y * width + x;
                let parts = near.iter().map(|(offset, weight)| {
                    pattern.samples[at.wrapping_add_signed(*offset)] * *weight
                });
                let mut sum: i32 = parts.sum();
                if let Some((luma, weight)) = luma {
                    sum += luma.mean([x, y], halved) * weight;
                }
                let value = pattern.samples[at] + round(sum, grain.coefficient_shift);
                pattern.samples[at] = value.clamp(-pattern.limit, pattern.limit - 1);
            }
        }
        pattern
    }

    /// The mean of luma where a sample of chroma is.
    fn mean(&self, [x, y]: [usize; 2], [half_x, half_y]: [usize; 2]) -> i32 {
        let [x, y] = [((x - 3) << half_x) + 3, ((y - 3) << half_y) + 3];
        let rows = (y..=y + half_y).map(|y| &self.samples[y * self.width..][x..=x + half_x]);
        round(rows.flatten().sum(), (half_x + half_y) as u32)
    }

    /// Mixes the grain of two blocks where they overlap.
    fn overlap(&self, old: i32, new: i32, at: usize, half: usize) -> i32 {
        let [old_weight, new_weight] = match (half, at) {
            (1, _) => [23, 22],
            (_, 0) => [27, 17],
            _ => [17, 27],
        };
        let sum = round(old * old_weight + new * new_weight, 5);
        sum.clamp(-self.limit, self.limit - 1)
    }

    /// The grain for 32 rows of luma, or as many of chroma as go with them, and
    /// for 2 more that overlap with the next ones.
    fn stripe(&self, grain: &Grain, number: usize, width: usize) -> Vec<i32> {
        let seeds = [number * 37 + 178, number * 173 + 105].map(|seed| (seed & 255) as u16);
        let mut random = Random(grain.seed ^ seeds[0] << 8 ^ seeds[1]);
        let [across, down] = self.halved.map(|half| 34 >> half);
        let mut stripe = vec![0; (width + 34) * down];
        for x in (0..width).step_by(32 >> self.halved[0]) {
            let place = random.bits(8);
            let [from_x, from_y] =
                [(place >> 4, 0), (place & 15, 1)].map(|(place, at)| match self.halved[at] {
                    0 => 9 + place * 2,
                    _ => 6 + place,
                });
            for y in 0..down {
                let from = &self.samples[(from_y + y) * self.width + from_x..][..across];
                let to = &mut stripe[y * (width + 34) + x..][..across];
                for (at, (to, from)) in to.iter_mut().zip(from).enumerate() {
                    *to = match grain.overlaps && x > 0 && at < 2 >> self.halved[0] {
                        true => self.overlap(*to, *from, at, self.halved[0]),
                        false => *from,
                    };
                }
            }
        }
        stripe
    }

    fn add(
        &self,
        grain: &Grain,
        sequence: &Sequence,
        at: usize,
        strengths: &[i32; 257],
        plane: &mut Plane,
        luma: Option<&Plane>,
    ) {
        let [half_x, half_y] = self.halved;
        let extra = sequence.depth - 8;
        let max = (1 << sequence.depth) - 1;
        let is_colour = at > 0 && sequence.colour.matrix != 0;
        let range = match grain.stays_in_range {
            true if is_colour => 16 << extra..=240 << extra,
            true => 16 << extra..=235 << extra,
            false => 0..=max,
        };
        let strength = |value: i32| {
            let place = (value >> extra) as usize;
            let rest = value & ((1 << extra) - 1);
            let [start, end] = [strengths[place], strengths[place + 1]];
            start + round((end - start) * rest, extra)
        };
        let width = plane.width;
        let step = 32 >> half_y;
        let mut last = Vec::new();
        for (number, rows) in plane.samples.chunks_mut(step * width).enumerate() {
            let stripe = self.stripe(grain, number, width);
            for (y, row) in rows.chunks_exact_mut(width).enumerate() {
                let luma = luma.map(|luma| luma.row((number * step + y) << half_y));
                for (x, sample) in row.iter_mut().enumerate() {
                    let mut noise = stripe[y * (width + 34) + x];
                    if grain.overlaps && number > 0 && y < 2 >> half_y {
                        let old = last[(y + step) * (width + 34) + x];
                        noise = self.overlap(old, noise, y, half_y);
                    }
                    let own = i32::from(*sample);
                    let mut value = own;
                    if let Some(luma) = luma {
                        let next = ((x << half_x) + half_x).min(luma.len() - 1);
                        let sum = i32::from(luma[x << half_x]) + i32::from(luma[next]);
                        value = (sum + 1) >> 1;
                        if !grain.chroma_from_luma {
                            let [own_weight, weight, offset] = grain.mixes[at - 1];
                            let sum = (value * weight + own * own_weight) >> 6;
                            value = (sum + (offset << extra)).clamp(0, max);
                        }
                    }
                    let noise = round(strength(value) * noise, grain.scaling_shift);
                    *sample = (own + noise).clamp(*range.start(), *range.end()) as u16;
                }
            }
            last = stripe;
        }
    }
}
