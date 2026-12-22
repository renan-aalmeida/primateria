//! The shape of CELT's bands: vectors of length 1, as pulses, as copies of
//! lower bands or as noise (RFC 6716, section 4.3.4).

use std::f32::consts::FRAC_PI_2;

use crate::allocate::{width, Allocation, Shape, COUNT};
use crate::range::RangeDecoder;
use crate::tables::*;

/// Values in the widest band.
const MOST: usize = 176;

/// What a frame says about all of its bands.
pub(crate) struct Settings<'a> {
    /// Short blocks in the frame, or 1.
    pub(crate) blocks: usize,
    /// How much pulses are spread out, 0 to 3.
    pub(crate) spread: usize,
    /// Each band's change of resolution between time and frequency.
    pub(crate) resolution: &'a [i32; COUNT],
    /// Bits for all of it, in eighths.
    pub(crate) total: i32,
}

/// Decodes the shapes of every band into `spectra`, and gives which short
/// blocks of each band have something.
pub(crate) fn decode(
    r: &mut RangeDecoder,
    seed: &mut u32,
    shape: &Shape,
    allocation: &Allocation,
    settings: &Settings,
    spectra: &mut [Vec<f32>; 2],
) -> [[u32; 2]; COUNT] {
    let &Shape {
        start, end, size, ..
    } = shape;
    let stereo = shape.channels == 2;
    let at = |band: usize| usize::from(BANDS[band]) << size;
    let mut dual = allocation.dual;
    let mut balance = allocation.balance;
    // The bands so far, for copies, from band `start` on.
    let mut done = [vec![0.0; at(end)], vec![0.0; at(end)]];
    let mut filled = [[0; 2]; COUNT];
    let mut source = 0;
    let mut renew = true;
    let mut decoder = Decoder {
        r,
        seed,
        settings,
        band: 0,
        size: size as i32,
        intensity: allocation.intensity,
        left: 0,
    };
    let [left, right] = spectra;
    for i in start..end {
        let n = at(i + 1) - at(i);
        let place = at(i) - at(start);
        let used = decoder.r.tell_eighths();
        if i > start {
            balance -= used;
        }
        decoder.band = i;
        decoder.left = settings.total - used - 1;
        let bits = if i < allocation.coded {
            let share = balance / 3.min(allocation.coded - i) as i32;
            let most = (decoder.left + 1).min(allocation.shape[i] + share);
            most.clamp(0, 16_383)
        } else {
            0
        };
        // Where copies come from: the last band that had enough bits.
        if (at(i) >= at(start) + n || i == start + 1) && (renew || source == 0) {
            source = i;
        }
        if i == start + 1 {
            // The second band may be wider than the first: repeat its end.
            let (first, second) = (at(i) - at(start), n);
            if second > first {
                for done in &mut done[..if dual { 2 } else { 1 }] {
                    done.copy_within(2 * first - second..first, first);
                }
            }
        }
        let all = (1u32 << settings.blocks) - 1;
        let mut fill = [all; 2];
        let mut copies = None;
        let whole = settings.spread == 3 && settings.blocks == 1 && settings.resolution[i] >= 0;
        if source != 0 && !whole {
            let from = (at(source) - at(start)).saturating_sub(n);
            copies = Some(from);
            let (low, high) = (from + at(start), from + at(start) + n);
            let first = (0..source).rev().find(|&b| at(b) <= low).unwrap_or(0);
            let last = (source..i).find(|&b| at(b) >= high).unwrap_or(i);
            fill = [0; 2];
            for filled in &filled[first..last.max(first + 1)] {
                fill[0] |= filled[0];
                fill[1] |= filled[1];
            }
        }
        if dual && i == allocation.intensity {
            dual = false;
            let [first, second] = &mut done;
            // Not what was repeated above, as in the reference.
            for (a, b) in first[..place].iter_mut().zip(second) {
                *a = 0.5 * (*a + *b);
            }
        }
        let copy = |done: &[f32]| {
            copies.map(|from| {
                let mut copy = [0.0; MOST];
                copy[..n].copy_from_slice(&done[from..from + n]);
                copy
            })
        };
        let x = &mut left[at(i)..at(i + 1)];
        let y = &mut right[at(i)..at(i + 1)];
        if dual {
            for (c, band) in [x, y].into_iter().enumerate() {
                let low = copy(&done[c]);
                let out = &mut done[c][place..place + n];
                filled[i][c] = decoder.one(
                    band,
                    bits / 2,
                    settings.blocks,
                    low,
                    Some(out),
                    1.0,
                    fill[c],
                );
            }
        } else {
            let low = copy(&done[0]);
            let out = &mut done[0][place..place + n];
            let fill = fill[0] | fill[1];
            let mask = if stereo {
                decoder.two(x, y, bits, low, out, fill)
            } else {
                decoder.one(x, bits, settings.blocks, low, Some(out), 1.0, fill)
            };
            filled[i] = [mask; 2];
        }
        balance += allocation.shape[i] + used;
        renew = bits > (n as i32) << 3;
    }
    filled
}

/// The split of a band in two halves, or into mid and side.
struct Split {
    /// Of a quarter turn, in 1/16384.
    angle: i32,
    near: f32,
    far: f32,
    /// Bits that the far half has less than the near one.
    difference: i32,
    /// Bits that the angle took.
    cost: i32,
    inverted: bool,
}

struct Decoder<'a, 'b, 'c> {
    r: &'a mut RangeDecoder<'b>,
    seed: &'a mut u32,
    settings: &'a Settings<'c>,
    band: usize,
    /// log2 of the frame's length in 2.5 ms.
    size: i32,
    intensity: usize,
    /// Bits left for all bands, in eighths.
    left: i32,
}

type Copy = Option<[f32; MOST]>;

impl Decoder<'_, '_, '_> {
    fn noise(&mut self) -> u32 {
        *self.seed = random(*self.seed);
        *self.seed
    }

    /// A band of one value: its sign.
    fn sign(&mut self, x: &mut [f32]) {
        let mut minus = false;
        if self.left >= 8 {
            minus = self.r.bits(1) == 1;
            self.left -= 8;
        }
        x[0] = if minus { -1.0 } else { 1.0 };
    }

    /// The bands of two channels, as mid and side.
    fn two(
        &mut self,
        x: &mut [f32],
        y: &mut [f32],
        mut bits: i32,
        low: Copy,
        out: &mut [f32],
        mut fill: u32,
    ) -> u32 {
        let n = x.len();
        let blocks = self.settings.blocks;
        if n == 1 {
            self.sign(x);
            self.sign(y);
            out[0] = x[0];
            return 1;
        }
        let whole = fill;
        let split = self.split(n, &mut bits, blocks, blocks, self.size, true, &mut fill);
        let mask;
        if n == 2 {
            // The side is at a right angle to mid: only its sign is sent.
            let side_bits = if matches!(split.angle, 0 | 16_384) {
                0
            } else {
                8
            };
            self.left -= split.cost + side_bits;
            let (long, short) = if split.angle > 8192 { (y, x) } else { (x, y) };
            let minus = side_bits > 0 && self.r.bits(1) == 1;
            let sign = if minus { -1.0 } else { 1.0 };
            mask = self.one(long, bits - side_bits, blocks, low, Some(out), 1.0, whole);
            (short[0], short[1]) = (-sign * long[1], sign * long[0]);
            let (x, y) = if split.angle > 8192 {
                (short, long)
            } else {
                (long, short)
            };
            for (x, y) in x.iter_mut().zip(&mut *y) {
                let (mid, side) = (split.near * *x, split.far * *y);
                (*x, *y) = (mid - side, mid + side);
            }
            if split.inverted {
                y.iter_mut().for_each(|v| *v = -*v);
            }
            return mask;
        }
        let (mut near, mut far) = split.share(bits);
        self.left -= split.cost;
        let before = self.left;
        if near >= far {
            let mut found = self.one(x, near, blocks, low, Some(out), 1.0, fill);
            let spare = near - (before - self.left);
            if spare > 24 && split.angle != 0 {
                far += spare - 24;
            }
            found |= self.one(y, far, blocks, None, None, split.far, fill >> blocks);
            mask = found;
        } else {
            let mut found = self.one(y, far, blocks, None, None, split.far, fill >> blocks);
            let spare = far - (before - self.left);
            if spare > 24 && split.angle != 16_384 {
                near += spare - 24;
            }
            found |= self.one(x, near, blocks, low, Some(out), 1.0, fill);
            mask = found;
        }
        merge(x, y, split.near);
        if split.inverted {
            y.iter_mut().for_each(|v| *v = -*v);
        }
        mask
    }

    /// One band. `low` is what to copy when there are no pulses; `out` gets
    /// the band for later copies.
    #[allow(clippy::too_many_arguments)]
    fn one(
        &mut self,
        x: &mut [f32],
        bits: i32,
        blocks: usize,
        mut low: Copy,
        out: Option<&mut [f32]>,
        gain: f32,
        mut fill: u32,
    ) -> u32 {
        const JOIN: [u32; 16] = [0, 1, 1, 1, 2, 3, 3, 3, 2, 3, 3, 3, 2, 3, 3, 3];
        const PART: [u32; 16] = [
            0x00, 0x03, 0x0C, 0x0F, 0x30, 0x33, 0x3C, 0x3F, 0xC0, 0xC3, 0xCC, 0xCF, 0xF0, 0xF3,
            0xFC, 0xFF,
        ];
        let n = x.len();
        if n == 1 {
            self.sign(x);
            if let Some(out) = out {
                out[0] = x[0];
            }
            return 1;
        }
        let long = blocks == 1;
        let mut change = self.settings.resolution[self.band];
        let joined = change.max(0) as usize;
        for k in 0..joined {
            if let Some(low) = &mut low {
                haar(&mut low[..n], 1 << k);
            }
            fill = JOIN[(fill & 15) as usize] | JOIN[(fill >> 4) as usize] << 2;
        }
        let mut blocks = blocks >> joined;
        let mut each = n / blocks;
        let mut parted = 0;
        while each % 2 == 0 && change < 0 {
            if let Some(low) = &mut low {
                haar(&mut low[..n], blocks);
            }
            fill |= fill << blocks;
            blocks *= 2;
            each /= 2;
            parted += 1;
            change += 1;
        }
        if blocks > 1 {
            if let Some(low) = &mut low {
                reorder(&mut low[..n], blocks << joined, long, false);
            }
        }
        let low = low.as_ref().map(|low| &low[..n]);
        let mut mask = self.part(x, bits, blocks, low, self.size, gain, fill);
        if blocks > 1 {
            reorder(x, blocks << joined, long, true);
        }
        for _ in 0..parted {
            blocks /= 2;
            mask |= mask >> blocks;
            haar(x, blocks);
        }
        for k in 0..joined {
            mask = PART[(mask & 15) as usize];
            haar(x, 1 << k);
        }
        blocks <<= joined;
        if let Some(out) = out {
            let scale = (n as f32).sqrt();
            out.iter_mut().zip(x).for_each(|(o, x)| *o = scale * *x);
        }
        mask & ((1 << blocks) - 1)
    }

    /// A band or a piece of one: split in half while it has too many bits for
    /// one codeword.
    #[allow(clippy::too_many_arguments)]
    fn part(
        &mut self,
        x: &mut [f32],
        mut bits: i32,
        blocks: usize,
        low: Option<&[f32]>,
        size: i32,
        gain: f32,
        mut fill: u32,
    ) -> u32 {
        let n = x.len();
        let row = CACHE_INDEX[(size + 1) as usize][self.band];
        let costs = &CACHE_BITS[row.max(0) as usize..];
        let costs = &costs[..=usize::from(costs[0])];
        let most = i32::from(costs[costs.len() - 1]);
        if size >= 0 && bits > most + 12 && n > 2 {
            let half = n / 2;
            let whole = blocks;
            if blocks == 1 {
                fill = fill & 1 | fill << 1;
            }
            let blocks = blocks.div_ceil(2);
            let size = size - 1;
            let mut split = self.split(half, &mut bits, blocks, whole, size, false, &mut fill);
            if whole > 1 && split.angle & 0x3FFF != 0 {
                // Fewer bits for what a loud block hides.
                split.difference = if split.angle > 8192 {
                    split.difference - (split.difference >> (4 - size))
                } else {
                    (split.difference + ((half as i32) << 3 >> (5 - size))).min(0)
                };
            }
            let (mut near, mut far) = split.share(bits);
            self.left -= split.cost;
            let before = self.left;
            let (x, y) = x.split_at_mut(half);
            let (low, high) = match low {
                Some(low) => (Some(&low[..half]), Some(&low[half..])),
                None => (None, None),
            };
            let (first, second) = (gain * split.near, gain * split.far);
            let place = whole / 2;
            if near >= far {
                let mask = self.part(x, near, blocks, low, size, first, fill);
                let spare = near - (before - self.left);
                if spare > 24 && split.angle != 0 {
                    far += spare - 24;
                }
                return mask
                    | self.part(y, far, blocks, high, size, second, fill >> blocks) << place;
            }
            let mask = self.part(y, far, blocks, high, size, second, fill >> blocks) << place;
            let spare = far - (before - self.left);
            if spare > 24 && split.angle != 16_384 {
                near += spare - 24;
            }
            return mask | self.part(x, near, blocks, low, size, first, fill);
        }
        let cost = |q: usize| if q == 0 { 0 } else { i32::from(costs[q]) + 1 };
        let mut q = closest(costs, bits);
        self.left -= cost(q);
        while self.left < 0 && q > 0 {
            self.left += cost(q);
            q -= 1;
            self.left -= cost(q);
        }
        if q > 0 {
            let pulses = if q < 8 { q } else { (8 + q % 8) << (q / 8 - 1) };
            return self.pulses(x, pulses, blocks, gain);
        }
        let all = (1 << blocks) - 1;
        fill &= all;
        if fill == 0 {
            x.fill(0.0);
            return 0;
        }
        let Some(low) = low else {
            for v in x.iter_mut() {
                *v = (self.noise() as i32 >> 20) as f32;
            }
            normalize(x, gain);
            return all;
        };
        for (v, low) in x.iter_mut().zip(low) {
            let plus = self.noise() & 0x8000 != 0;
            *v = low + if plus { 1.0 / 256.0 } else { -1.0 / 256.0 };
        }
        normalize(x, gain);
        fill
    }

    /// Reads how a band splits into two halves of `n` values.
    #[allow(clippy::too_many_arguments)]
    fn split(
        &mut self,
        n: usize,
        bits: &mut i32,
        blocks: usize,
        whole: usize,
        size: i32,
        stereo: bool,
        fill: &mut u32,
    ) -> Split {
        let cap = LOG_WIDTH[self.band] + size * 8;
        let offset = (cap >> 1) - if stereo && n == 2 { 16 } else { 4 };
        let mut steps = steps(n as i32, *bits, offset, cap, stereo);
        if stereo && self.band >= self.intensity {
            steps = 1;
        }
        let before = self.r.tell_eighths();
        let mut angle = 0;
        let mut inverted = false;
        if steps > 1 {
            let half = steps / 2;
            let index = if stereo && n > 2 {
                // The first half is three times as likely.
                let total = 3 * (half + 1) + half;
                let place = self.r.place(total);
                let index = if place < 3 * (half + 1) {
                    place / 3
                } else {
                    place - 2 * (half + 1)
                };
                let low = |i: u32| {
                    if i <= half {
                        3 * i
                    } else {
                        i + 2 * (half + 1)
                    }
                };
                self.r.take(low(index), low(index + 1), total);
                index
            } else if whole > 1 || stereo {
                self.r.uniform(steps + 1)
            } else {
                // Most likely in the middle, less to both sides.
                let total = (half + 1) * (half + 1);
                let place = self.r.place(total);
                let (index, low, count);
                if place < half * (half + 1) / 2 {
                    index = ((8 * place + 1).isqrt() - 1) / 2;
                    count = index + 1;
                    low = index * (index + 1) / 2;
                } else {
                    index = (2 * (steps + 1) - (8 * (total - place - 1) + 1).isqrt()) / 2;
                    count = steps + 1 - index;
                    low = total - count * (count + 1) / 2;
                }
                self.r.take(low, low + count, total);
                index
            };
            angle = (index * 16_384 / steps) as i32;
        } else if stereo && *bits > 16 && self.left > 16 {
            inverted = self.r.chance(2);
        }
        let cost = self.r.tell_eighths() - before;
        *bits -= cost;
        let all = (1 << blocks) - 1;
        let (near, far, difference) = match angle {
            0 => {
                *fill &= all;
                (32_767, 0, -16_384)
            }
            16_384 => {
                *fill &= all << blocks;
                (0, 32_767, 16_384)
            }
            _ => {
                let (near, far) = (cosine(angle), cosine(16_384 - angle));
                let ratio = log2_ratio(far, near);
                (near, far, scaled((n as i32 - 1) << 7, ratio))
            }
        };
        Split {
            angle,
            near: near as f32 / 32_768.0,
            far: far as f32 / 32_768.0,
            difference,
            cost,
            inverted,
        }
    }

    /// `count` pulses, spread out and scaled to a length of `gain`.
    fn pulses(&mut self, x: &mut [f32], count: usize, blocks: usize, gain: f32) -> u32 {
        let n = x.len();
        let mut values = [0i32; MOST];
        let values = &mut values[..n];
        codeword(self.r, values, count);
        let length: i32 = values.iter().map(|v| v * v).sum();
        let scale = gain / (length as f32).sqrt();
        x.iter_mut()
            .zip(&*values)
            .for_each(|(x, &v)| *x = scale * v as f32);
        spread(x, blocks, count, self.settings.spread);
        let each = n / blocks;
        let parts = values.chunks_exact(each).take(blocks).enumerate();
        parts.fold(0, |mask, (i, part)| {
            mask | u32::from(part.iter().any(|&v| v != 0)) << i
        })
    }
}

impl Split {
    /// Bits for the near and the far half.
    fn share(&self, bits: i32) -> (i32, i32) {
        let near = ((bits - self.difference) / 2).min(bits).max(0);
        (near, bits - near)
    }
}

/// Steps that a split's angle has.
fn steps(n: i32, bits: i32, offset: i32, cap: i32, stereo: bool) -> u32 {
    const POWERS: [u32; 8] = [
        16_384, 17_866, 19_483, 21_247, 23_170, 25_267, 27_554, 30_048,
    ];
    let values = 2 * n - 1 - i32::from(stereo && n == 2);
    let q = ((bits + values * offset) / values)
        .min(bits - cap - 32)
        .min(64);
    if q < 4 {
        return 1;
    }
    let steps = POWERS[(q & 7) as usize] >> (14 - (q >> 3));
    steps.div_ceil(2) * 2
}

/// `a b / 2^15`, rounded.
fn scaled(a: i32, b: i32) -> i32 {
    (16_384 + i32::from(a as i16) * i32::from(b as i16)) >> 15
}

/// The cosine of `angle` 1/16384ths of a quarter turn, Q15, the same on every
/// machine.
fn cosine(angle: i32) -> i32 {
    let square = (4096 + angle * angle) >> 13;
    let inner = scaled(square, 8277 + scaled(-626, square));
    1 + 32_767 - square + scaled(square, -7651 + inner)
}

/// log2 of `a / b`, Q11.
fn log2_ratio(a: i32, b: i32) -> i32 {
    let parts = |v: i32| {
        let log = 32 - v.leading_zeros() as i32;
        let v = v << (15 - log);
        (log, scaled(v, scaled(v, -2597) + 7932))
    };
    let ((a_log, a), (b_log, b)) = (parts(a), parts(b));
    (a_log - b_log) * (1 << 11) + a - b
}

/// The entry of `costs` closest to `bits`: how many pulses, in steps.
fn closest(costs: &[u8], bits: i32) -> usize {
    let bits = bits - 1;
    let (mut low, mut high) = (0, costs.len() - 1);
    for _ in 0..6 {
        let middle = (low + high).div_ceil(2);
        if i32::from(costs[middle]) >= bits {
            high = middle;
        } else {
            low = middle;
        }
    }
    let below = if low == 0 { -1 } else { i32::from(costs[low]) };
    if bits - below <= i32::from(costs[high]) - bits {
        low
    } else {
        high
    }
}

/// Sums and differences of neighbours that are `stride` apart.
fn haar(x: &mut [f32], stride: usize) {
    const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;
    for pair in x.chunks_exact_mut(2 * stride) {
        let (low, high) = pair.split_at_mut(stride);
        for (a, b) in low.iter_mut().zip(high) {
            let (p, q) = (HALF * *a, HALF * *b);
            (*a, *b) = (p + q, p - q);
        }
    }
}

/// Puts the values of each of `blocks` blocks together, or, with `back`,
/// between each other again. Blocks that come from one long one go by
/// frequency.
fn reorder(x: &mut [f32], blocks: usize, long: bool, back: bool) {
    const ORDER: [usize; 30] = [
        1, 0, 3, 0, 2, 1, 7, 0, 4, 3, 6, 1, 5, 2, 15, 0, 8, 7, 12, 3, 11, 4, 14, 1, 9, 6, 13, 2,
        10, 5,
    ];
    let mut copy = [0.0; MOST];
    let each = x.len() / blocks;
    for i in 0..blocks {
        let place = if long { ORDER[blocks - 2 + i] } else { i };
        for j in 0..each {
            if back {
                copy[j * blocks + i] = x[place * each + j];
            } else {
                copy[place * each + j] = x[j * blocks + i];
            }
        }
    }
    let len = x.len();
    x.copy_from_slice(&copy[..len]);
}

/// Scales `x` to a length of `gain`.
fn normalize(x: &mut [f32], gain: f32) {
    let length = 1e-15 + x.iter().map(|v| v * v).sum::<f32>();
    let scale = gain / length.sqrt();
    x.iter_mut().for_each(|v| *v *= scale);
}

/// Mid, of length 1 before `gain`, and side to left and right, of length 1.
fn merge(x: &mut [f32], y: &mut [f32], gain: f32) {
    let both: f32 = x.iter().zip(&*y).map(|(x, y)| x * y).sum();
    let side: f32 = y.iter().map(|y| y * y).sum();
    let (sum, cross) = (gain * gain + side, 2.0 * gain * both);
    let (left, right) = (sum - cross, sum + cross);
    if left < 6e-4 || right < 6e-4 {
        y.copy_from_slice(x);
        return;
    }
    let (left, right) = (1.0 / left.sqrt(), 1.0 / right.sqrt());
    for (x, y) in x.iter_mut().zip(y) {
        let mid = gain * *x;
        (*x, *y) = (left * (mid - *y), right * (mid + *y));
    }
}

/// Fills blocks that a transient left empty with noise as loud as the two
/// frames before. `rise` is how much louder a band of a channel is now.
pub(crate) fn fill_holes(
    spectra: &mut [Vec<f32>; 2],
    shape: &Shape,
    filled: &[[u32; 2]; COUNT],
    bits: &[i32; COUNT],
    rise: impl Fn(usize, usize) -> f32,
    mut seed: u32,
) {
    let blocks = 1 << shape.size;
    for i in shape.start..shape.end {
        let n = width(i) as usize;
        let depth = ((1 + bits[i]) / n as i32) >> shape.size;
        let most = 0.5 * (-0.125 * depth as f32).exp2();
        let from = usize::from(BANDS[i]) * blocks;
        for (c, spectrum) in spectra[..shape.channels].iter_mut().enumerate() {
            let mut level = 2.0 * (-rise(i, c).max(0.0)).exp2();
            if shape.size == 3 {
                level *= std::f32::consts::SQRT_2;
            }
            let level = level.min(most) / ((n * blocks) as f32).sqrt();
            let band = &mut spectrum[from..from + n * blocks];
            let mut changed = false;
            for k in (0..blocks).filter(|k| filled[i][c] >> k & 1 == 0) {
                for v in band[k..].iter_mut().step_by(blocks) {
                    seed = random(seed);
                    *v = if seed & 0x8000 != 0 { level } else { -level };
                }
                changed = true;
            }
            if changed {
                normalize(band, 1.0);
            }
        }
    }
}

fn random(seed: u32) -> u32 {
    seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223)
}

/// Turns neighbours a little towards each other, so that few pulses do not
/// sound like tones.
fn spread(x: &mut [f32], blocks: usize, pulses: usize, amount: usize) {
    let len = x.len();
    if 2 * pulses >= len || amount == 0 {
        return;
    }
    let factor = [15, 10, 5][amount - 1];
    let gain = len as f32 / (len + factor * pulses) as f32;
    let angle = 0.5 * gain * gain;
    let (c, s) = ((FRAC_PI_2 * angle).cos(), (FRAC_PI_2 * (1.0 - angle)).cos());
    let mut far = 0;
    if len >= 8 * blocks {
        far = 1;
        while (far * far + far) * blocks + (blocks >> 2) < len {
            far += 1;
        }
    }
    for block in x.chunks_exact_mut(len / blocks) {
        if far > 0 {
            turn(block, far, s, c);
        }
        turn(block, 1, c, s);
    }
}

fn turn(x: &mut [f32], stride: usize, c: f32, s: f32) {
    let len = x.len();
    let mut pair = |i: usize| {
        let (a, b) = (x[i], x[i + stride]);
        x[i + stride] = c * b + s * a;
        x[i] = c * a - s * b;
    };
    (0..len.saturating_sub(stride)).for_each(&mut pair);
    (0..len.saturating_sub(2 * stride)).rev().for_each(pair);
}

/// Reads which of the ways to place `pulses` pulses, with signs, on `out` it
/// is.
fn codeword(r: &mut RangeDecoder, out: &mut [i32], pulses: usize) {
    // Ways to place up to k pulses on the values from here on, where the
    // first one is not 0 and positive, or there are none.
    let mut ways = [0u32; 130];
    let mut k = pulses;
    let row = &mut ways[..k + 2];
    row[1] = 1;
    for (j, way) in row.iter_mut().enumerate().skip(2) {
        *way = 2 * j as u32 - 1;
    }
    for _ in 2..out.len() {
        let mut last = 1u32;
        for j in 2..row.len() {
            let next = row[j].wrapping_add(row[j - 1]).wrapping_add(last);
            row[j - 1] = last;
            last = next;
        }
        row[k + 1] = last;
    }
    let mut index = r.uniform(row[k].wrapping_add(row[k + 1]));
    for value in out {
        let minus = index >= row[k + 1];
        if minus {
            index -= row[k + 1];
        }
        let before = k;
        while row[k] > index {
            k -= 1;
        }
        index -= row[k];
        let count = (before - k) as i32;
        *value = if minus { -count } else { count };
        // The same for one value less.
        let mut last = 0u32;
        for j in 1..k + 2 {
            let next = row[j].wrapping_sub(row[j - 1]).wrapping_sub(last);
            row[j - 1] = last;
            last = next;
        }
        row[k + 1] = last;
    }
}
