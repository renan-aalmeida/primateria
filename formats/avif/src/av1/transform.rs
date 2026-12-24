//! From coefficients to what is added to a prediction (AV1, 7.13).

use super::frame::{Plane, Size};

/// A transform in one direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Dct,
    Adst,
    /// The same, and then the other way around.
    Flipped,
    Identity,
}

/// The transforms down and across.
pub(super) type Kinds = [Kind; 2];

/// Eight rows or columns at once, so that the compiler can use vectors.
type Lanes = [i32; 8];
type Lines = [Lanes; 64];

/// Room for what is between the two directions: eight columns after the other.
pub(super) type Between = [Lines; 8];

/// Adds the transform of `coefficients` to the block at `(x, y)`. They are in
/// rows of at most 32, and all are 0 but in the first `used` rows. No kinds are
/// for lossless blocks.
pub(super) fn add(
    plane: &mut Plane,
    [x, y]: [usize; 2],
    size: Size,
    kinds: Option<Kinds>,
    coefficients: &[i32],
    used: usize,
    between: &mut Between,
) {
    let (w, h) = (size.wide(), size.high());
    let stored = w.min(32);
    let is_oblong = size.w.abs_diff(size.h) == 1;
    let row_limit = 1 << (plane.depth + 7);
    let column_limit = 1 << (plane.depth + 5).max(15);
    let (row_shift, column_shift) = match (kinds, size.w + size.h) {
        (None, _) => (0, 0),
        (_, 4 | 5) => (0, 4),
        (_, 6 | 7 | 9 | 11) => (1, 4),
        _ => (2, 4),
    };

    let mut lines = [[0; 8]; 64];
    for first in (0..used).step_by(8) {
        for (row, values) in coefficients[first * stored..]
            .chunks_exact(stored)
            .take(8)
            .enumerate()
        {
            for (line, value) in lines.iter_mut().zip(values) {
                line[row] = *value;
            }
        }
        lines[stored..w].fill([0; 8]);
        if is_oblong {
            each(&mut lines[..w], |value| round(value.wrapping_mul(2896), 12));
        }
        match kinds {
            Some([_, across]) => transform(&mut lines, size.w, across, row_limit),
            None => walsh_hadamard(&mut lines, 2),
        }
        each(&mut lines[..w], |value| {
            round(value, row_shift).clamp(-column_limit, column_limit - 1)
        });
        for (lines, between) in lines[..w].chunks(8).zip(&mut *between) {
            for (row, to) in between[first..first + 8].iter_mut().enumerate() {
                for (to, line) in to.iter_mut().zip(lines) {
                    *to = line[row];
                }
            }
        }
    }

    let [flips_down, flips_across] = match kinds {
        Some(kinds) => kinds.map(|kind| kind == Kind::Flipped),
        None => [false; 2],
    };
    let max = (1 << plane.depth) - 1;
    for (first, between) in (0..w).step_by(8).zip(between) {
        lines[..used].copy_from_slice(&between[..used]);
        lines[used..h].fill([0; 8]);
        match kinds {
            Some([down, _]) => transform(&mut lines, size.h, down, column_limit),
            None => walsh_hadamard(&mut lines, 0),
        }
        for (row, line) in lines[..h].iter().enumerate() {
            let row = if flips_down { h - 1 - row } else { row };
            let samples = &mut plane.samples[(y + row) * plane.width + x..][..w];
            let add = |(sample, value): (&mut u16, &i32)| {
                let sum = i32::from(*sample) + round(*value, column_shift);
                *sample = sum.clamp(0, max) as u16;
            };
            match flips_across {
                false => samples[first..].iter_mut().zip(line).for_each(add),
                true => samples[..w - first]
                    .iter_mut()
                    .rev()
                    .zip(line)
                    .for_each(add),
            }
        }
    }
}

/// Values that a damaged file makes too large wrap around.
fn round(value: i32, shift: u32) -> i32 {
    value.wrapping_add(1 << shift >> 1) >> shift
}

fn each(lines: &mut [Lanes], change: impl Fn(i32) -> i32) {
    for line in lines {
        *line = line.map(&change);
    }
}

fn transform(lines: &mut Lines, log: u8, kind: Kind, limit: i32) {
    let mut lines = Work { lines, limit };
    match (kind, log) {
        (Kind::Dct, 2) => lines.dct::<2>(),
        (Kind::Dct, 3) => lines.dct::<3>(),
        (Kind::Dct, 4) => lines.dct::<4>(),
        (Kind::Dct, 5) => lines.dct::<5>(),
        (Kind::Dct, _) => lines.dct::<6>(),
        (Kind::Adst | Kind::Flipped, 2) => lines.adst_4(),
        (Kind::Adst | Kind::Flipped, 3) => lines.adst_8(),
        (Kind::Adst | Kind::Flipped, _) => lines.adst_16(),
        // The square root of 2 for each step up in size, times 4096. What is
        // whole is left out of the products, so that they fit.
        (Kind::Identity, 2) => each(&mut lines.lines[..4], |value| {
            value.wrapping_add(round(value.wrapping_mul(1697), 12))
        }),
        (Kind::Identity, 3) => each(&mut lines.lines[..8], |value| value.wrapping_mul(2)),
        (Kind::Identity, 4) => each(&mut lines.lines[..16], |value| {
            (value.wrapping_mul(2)).wrapping_add(round(value.wrapping_mul(3394), 12))
        }),
        (Kind::Identity, _) => each(&mut lines.lines[..32], |value| value.wrapping_mul(4)),
    }
}

fn walsh_hadamard(lines: &mut Lines, shift: u32) {
    for lane in 0..8 {
        let [mut a, mut c, mut d, mut b] = [0, 1, 2, 3].map(|at| lines[at][lane] >> shift);
        a += c;
        d -= b;
        let e = (a - d) >> 1;
        b = e - b;
        c = e - c;
        a -= b;
        d += c;
        for (line, value) in lines.iter_mut().zip([a, b, c, d]) {
            line[lane] = value;
        }
    }
}

/// 4096 times the cosine of `angle` / 128 of half a turn.
fn cosine(angle: usize) -> i32 {
    const QUARTER: [i16; 65] = [
        4096, 4095, 4091, 4085, 4076, 4065, 4052, 4036, 4017, 3996, 3973, 3948, 3920, 3889, 3857,
        3822, 3784, 3745, 3703, 3659, 3612, 3564, 3513, 3461, 3406, 3349, 3290, 3229, 3166, 3102,
        3035, 2967, 2896, 2824, 2751, 2675, 2598, 2520, 2440, 2359, 2276, 2191, 2106, 2019, 1931,
        1842, 1751, 1660, 1567, 1474, 1380, 1285, 1189, 1092, 995, 897, 799, 700, 601, 501, 401,
        301, 201, 101, 0,
    ];
    let angle = angle % 256;
    let half = angle.min(256 - angle);
    match half {
        ..=64 => QUARTER[half].into(),
        _ => -i32::from(QUARTER[128 - half]),
    }
}

/// The lowest `count` bits the other way around.
fn reversed(count: u32, value: usize) -> usize {
    value.reverse_bits() >> (usize::BITS - count)
}

struct Work<'a> {
    lines: &'a mut Lines,
    /// Sums stay below this, and not below its negative.
    limit: i32,
}

impl Work<'_> {
    /// Turns the pair of `a` and `b` by an angle.
    #[inline(always)]
    fn turn(&mut self, a: usize, b: usize, angle: usize) {
        let (cosine, sine) = (cosine(angle), cosine(angle + 192));
        let (first, second) = (self.lines[a], self.lines[b]);
        // The products of 12 bits per sample do not always fit.
        let is_wide = self.limit > 1 << 17;
        let mix = |x: i32, by: i32, y: i32, and: i32| match is_wide {
            true => {
                let [x, by, y, and] = [x, by, y, and].map(i64::from);
                ((x * by + y * and + 2048) >> 12) as i32
            }
            false => round(x.wrapping_mul(by).wrapping_add(y.wrapping_mul(and)), 12),
        };
        self.lines[a] = std::array::from_fn(|at| mix(first[at], cosine, second[at], -sine));
        self.lines[b] = std::array::from_fn(|at| mix(first[at], sine, second[at], cosine));
    }

    /// The same, and they change places.
    #[inline(always)]
    fn turn_swapped(&mut self, a: usize, b: usize, angle: usize) {
        self.turn(a, b, angle);
        self.lines.swap(a, b);
    }

    /// The sum goes to `a` and the difference to `b`.
    #[inline(always)]
    fn sum(&mut self, a: usize, b: usize) {
        let (first, second) = (self.lines[a], self.lines[b]);
        let limit = self.limit;
        let clamp = |value: i32| value.clamp(-limit, limit - 1);
        self.lines[a] = std::array::from_fn(|at| clamp(first[at].wrapping_add(second[at])));
        self.lines[b] = std::array::from_fn(|at| clamp(first[at].wrapping_sub(second[at])));
    }

    /// The same, or the other way around.
    #[inline(always)]
    fn sum_or(&mut self, a: usize, b: usize, is_swapped: bool) {
        match is_swapped {
            false => self.sum(a, b),
            true => self.sum(b, a),
        }
    }

    /// The steps are those of 7.13.2.3, with the same numbers.
    fn dct<const N: u32>(&mut self) {
        for at in 0..1 << N {
            let other = reversed(N, at);
            if at < other {
                self.lines.swap(at, other);
            }
        }
        if N == 6 {
            (0..16).for_each(|i| self.turn(32 + i, 63 - i, 63 - 4 * reversed(4, i)));
            // 2
        }
        if N >= 5 {
            (0..8).for_each(|i| self.turn(16 + i, 31 - i, 6 + (reversed(3, 7 - i) << 3)));
            // 3
        }
        if N == 6 {
            (0..16).for_each(|i| self.sum_or(32 + i * 2, 33 + i * 2, i % 2 == 1));
            // 4
        }
        if N >= 4 {
            (0..4).for_each(|i| self.turn(8 + i, 15 - i, 12 + (reversed(2, 3 - i) << 4)));
            // 5
        }
        if N >= 5 {
            (0..8).for_each(|i| self.sum_or(16 + 2 * i, 17 + 2 * i, i % 2 == 1));
            // 6
        }
        if N == 6 {
            for (i, j) in pairs(4, 2) {
                let angle = 60 - 16 * reversed(2, i) + 64 * j;
                self.turn_swapped(62 - i * 4 - j, 33 + i * 4 + j, angle); // 7
            }
        }
        if N >= 3 {
            (0..2).for_each(|i| self.turn(4 + i, 7 - i, 56 - 32 * i)); // 8
        }
        if N >= 4 {
            (0..4).for_each(|i| self.sum_or(8 + 2 * i, 9 + 2 * i, i % 2 == 1)); // 9
        }
        if N >= 5 {
            for (i, j) in pairs(2, 2) {
                let angle = 24 + (j << 6) + ((1 - i) << 5);
                self.turn_swapped(30 - 4 * i - j, 17 + 4 * i + j, angle); // 10
            }
        }
        if N == 6 {
            for (i, j) in pairs(8, 2) {
                self.sum_or(32 + i * 4 + j, 35 + i * 4 - j, i % 2 == 1); // 11
            }
        }
        self.turn_swapped(0, 1, 32); // 12
        self.turn(2, 3, 48);
        if N >= 3 {
            (0..2).for_each(|i| self.sum_or(4 + 2 * i, 5 + 2 * i, i == 1)); // 13
        }
        if N >= 4 {
            (0..2).for_each(|i| self.turn_swapped(14 - i, 9 + i, 48 + 64 * i)); // 14
        }
        if N >= 5 {
            for (i, j) in pairs(4, 2) {
                self.sum_or(16 + 4 * i + j, 19 + 4 * i - j, i % 2 == 1); // 15
            }
        }
        if N == 6 {
            for (i, j) in pairs(2, 4) {
                let angle = 56 - i * 32 + (j >> 1) * 64;
                self.turn_swapped(61 - i * 8 - j, 34 + i * 8 + j, angle); // 16
            }
        }
        (0..2).for_each(|i| self.sum(i, 3 - i)); // 17
        if N >= 3 {
            self.turn_swapped(6, 5, 32); // 18
        }
        if N >= 4 {
            for (i, j) in pairs(2, 2) {
                self.sum_or(8 + 4 * i + j, 11 + 4 * i - j, i == 1); // 19
            }
        }
        if N >= 5 {
            (0..4).for_each(|i| self.turn_swapped(29 - i, 18 + i, 48 + (i >> 1) * 64));
            // 20
        }
        if N == 6 {
            for (i, j) in pairs(4, 4) {
                self.sum_or(32 + 8 * i + j, 39 + 8 * i - j, i % 2 == 1); // 21
            }
        }
        if N >= 3 {
            (0..4).for_each(|i| self.sum(i, 7 - i)); // 22
        }
        if N >= 4 {
            (0..2).for_each(|i| self.turn_swapped(13 - i, 10 + i, 32)); // 23
        }
        if N >= 5 {
            for (i, j) in pairs(2, 4) {
                self.sum_or(16 + i * 8 + j, 23 + i * 8 - j, i == 1); // 24
            }
        }
        if N == 6 {
            (0..8).for_each(|i| self.turn_swapped(59 - i, 36 + i, 48 + i / 4 * 64));
            // 25
        }
        if N >= 4 {
            (0..8).for_each(|i| self.sum(i, 15 - i)); // 26
        }
        if N >= 5 {
            (0..4).for_each(|i| self.turn_swapped(27 - i, 20 + i, 32)); // 27
        }
        if N == 6 {
            for i in 0..8 {
                self.sum(32 + i, 47 - i); // 28
                self.sum(63 - i, 48 + i);
            }
        }
        if N >= 5 {
            (0..16).for_each(|i| self.sum(i, 31 - i)); // 29
        }
        if N == 6 {
            (0..8).for_each(|i| self.turn_swapped(55 - i, 40 + i, 32)); // 30
            (0..32).for_each(|i| self.sum(i, 63 - i)); // 31
        }
    }

    fn adst_4(&mut self) {
        const SINES: [i32; 4] = [1321, 2482, 3344, 3803];
        for lane in 0..8 {
            let [a, b, c, d] = [0, 1, 2, 3].map(|at| self.lines[at][lane]);
            let by = |value: i32, sine: usize| value.wrapping_mul(SINES[sine]);
            let first = by(a, 0).wrapping_add(by(c, 3)).wrapping_add(by(d, 1));
            let second = by(a, 1).wrapping_sub(by(c, 0)).wrapping_sub(by(d, 3));
            let third = by(a.wrapping_sub(c).wrapping_add(d), 2);
            let shared = by(b, 2);
            let out = [
                first.wrapping_add(shared),
                second.wrapping_add(shared),
                third,
                first.wrapping_add(second).wrapping_sub(shared),
            ];
            for (line, value) in self.lines.iter_mut().zip(out) {
                line[lane] = round(value, 12);
            }
        }
    }

    fn adst_input(&mut self, count: usize) {
        let before = *self.lines;
        for (at, line) in self.lines[..count].iter_mut().enumerate() {
            *line = before[if at % 2 == 1 { at - 1 } else { count - at - 1 }];
        }
    }

    fn adst_output(&mut self, n: u32) {
        let before = *self.lines;
        for (at, line) in self.lines[..1 << n].iter_mut().enumerate() {
            // The bits of the Gray code of the place, the other way around.
            let from = &before[reversed(4, at ^ at >> 1) >> (4 - n)];
            *line = match at % 2 {
                0 => *from,
                _ => from.map(i32::wrapping_neg),
            };
        }
    }

    fn adst_8(&mut self) {
        self.adst_input(8);
        (0..4).for_each(|i| self.turn_swapped(2 * i, 2 * i + 1, 60 - 16 * i));
        (0..4).for_each(|i| self.sum(i, 4 + i));
        (0..2).for_each(|i| self.turn_swapped(4 + 3 * i, 5 + i, 48 - 32 * i));
        pairs(2, 2).for_each(|(i, j)| self.sum(4 * j + i, 2 + 4 * j + i));
        (0..2).for_each(|i| self.turn_swapped(2 + 4 * i, 3 + 4 * i, 32));
        self.adst_output(3);
    }

    fn adst_16(&mut self) {
        self.adst_input(16);
        (0..8).for_each(|i| self.turn_swapped(2 * i, 2 * i + 1, 62 - 8 * i));
        (0..8).for_each(|i| self.sum(i, 8 + i));
        for i in 0..2 {
            self.turn_swapped(8 + 2 * i, 9 + 2 * i, 56 - 32 * i);
            self.turn_swapped(13 + 2 * i, 12 + 2 * i, 8 + 32 * i);
        }
        pairs(4, 2).for_each(|(i, j)| self.sum(8 * j + i, 4 + 8 * j + i));
        for (i, j) in pairs(2, 2) {
            self.turn_swapped(4 + 8 * j + 3 * i, 5 + 8 * j + i, 48 - 32 * i);
        }
        pairs(2, 4).for_each(|(i, j)| self.sum(4 * j + i, 2 + 4 * j + i));
        (0..4).for_each(|i| self.turn_swapped(2 + 4 * i, 3 + 4 * i, 32));
        self.adst_output(4);
    }
}

fn pairs(first: usize, second: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..first).flat_map(move |i| (0..second).map(move |j| (i, j)))
}
