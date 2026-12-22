//! The coefficients of a block (H.265, 7.3.8.11 and 8.6.3).

use primateria_core::{Error, Result};

use super::cabac;
use super::scan::PLACES;
use super::slice::Trees;
use super::transform::{self, Kind};

/// The context that tells whether a coefficient is zero: in a block of 4 by 4,
/// and in a group of a larger one by which groups after it have any, the one
/// to the right (1) and the one below (2).
const IN_BLOCK: [u8; 16] = [0, 1, 4, 5, 2, 3, 4, 5, 6, 6, 8, 8, 7, 7, 8, 8];
const IN_GROUP: [[u8; 16]; 4] = [
    [2, 1, 1, 0, 1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0],
    [2, 2, 2, 2, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0],
    [2, 1, 0, 0, 2, 1, 0, 0, 2, 1, 0, 0, 2, 1, 0, 0],
    [2; 16],
];

/// The scale of a coefficient, by QP modulo 6.
const SCALES: [i64; 6] = [40, 45, 51, 57, 64, 72];

impl Trees<'_> {
    /// Reads the block at `(x, y)` of a plane and adds it to the prediction,
    /// which went in the direction `mode`.
    pub(super) fn residual(
        &mut self,
        plane: usize,
        x: usize,
        y: usize,
        log2: u32,
        mode: u8,
        qp: i32,
    ) -> Result<()> {
        let is_chroma = usize::from(plane > 0);
        let skip = self.pps.transform_skip
            && !self.lossless
            && log2 == 2
            && self.cabac.bin(cabac::TRANSFORM_SKIP + is_chroma);
        // Blocks that run along the scan's lines are scanned that way.
        let scan = match mode {
            6..=14 if log2 == 2 || log2 == 3 && plane == 0 => 2,
            22..=30 if log2 == 2 || log2 == 3 && plane == 0 => 1,
            _ => 0,
        };
        let last = self.last_place(log2, is_chroma == 1, scan == 2);
        let groups = &PLACES[log2 as usize - 2][scan];
        let places = &PLACES[2][scan];
        let find = |list: &[u8; 64], x: usize, y: usize| {
            let place = (x | y << 3) as u8;
            list.iter().position(|other| *other == place).unwrap_or(0)
        };
        let last_group = find(groups, last.0 / 4, last.1 / 4);
        let last_in_group = find(places, last.0 % 4, last.1 % 4);

        let depth = self.frame.planes[plane].depth;
        let shift = depth + log2 - 5;
        let scale = SCALES[qp as usize % 6] << (qp / 6);
        let scales = self.scales(plane, log2);
        let start_of_kind = cabac::SIGNIFICANT + 27 * is_chroma;
        let start_of_group = match (log2, plane) {
            (3, 0) if scan == 0 => 9,
            (3, 0) => 15,
            (3, _) => 9,
            (_, 0) => 21,
            _ => 12,
        };

        // Which groups have coefficients: a row of bits each.
        let mut coded = [0u8; 9];
        let mut extent = (0, 0);
        let mut over_1 = 1;
        for group in (0..=last_group).rev() {
            let (across, down) = (groups[group] & 7, usize::from(groups[group] >> 3));
            let right = coded[down] >> across >> 1 & 1;
            let below = coded[down + 1] >> across & 1;
            let is_inner = group > 0 && group < last_group;
            if is_inner {
                let context = usize::from(right | below) + 2 * is_chroma;
                if !self.cabac.bin(cabac::CODED_GROUP + context) {
                    continue;
                }
            }
            coded[down] |= 1 << across;

            // The places of the coefficients that are not zero, last first.
            let mut found = [0; 16];
            let mut count = 0;
            let mut before = 16;
            if group == last_group {
                found[0] = last_in_group;
                count = 1;
                before = last_in_group;
            }
            let contexts = match log2 {
                2 => &IN_BLOCK,
                _ => &IN_GROUP[usize::from(right | below << 1)],
            };
            let mut start = start_of_kind;
            if log2 > 2 {
                start += start_of_group;
                if plane == 0 && group > 0 {
                    start += 3;
                }
            }
            for at in (1..before).rev() {
                let place = places[at];
                let context = contexts[usize::from(place & 3 | place >> 3 << 2)];
                if self.cabac.bin(start + usize::from(context)) {
                    found[count] = at;
                    count += 1;
                }
            }
            if before > 0 {
                // A group that has some, but none so far, has its first.
                let has_first = is_inner && count == 0 || {
                    let context = match group {
                        0 => start_of_kind,
                        _ => start + usize::from(contexts[0]),
                    };
                    self.cabac.bin(context)
                };
                if has_first {
                    found[count] = 0;
                    count += 1;
                }
            }
            if count == 0 {
                continue;
            }
            let found = &found[..count];

            let mut levels = [1u32; 16];
            let set = if group == 0 || is_chroma == 1 { 0 } else { 2 } + usize::from(over_1 == 0);
            over_1 = 1;
            let mut first_over_1 = None;
            for (at, level) in levels[..count.min(8)].iter_mut().enumerate() {
                let context = set * 4 + over_1.min(3) + 16 * is_chroma;
                if self.cabac.bin(cabac::OVER_1 + context) {
                    *level = 2;
                    over_1 = 0;
                    first_over_1 = first_over_1.or(Some(at));
                } else if over_1 > 0 {
                    over_1 += 1;
                }
            }
            if let Some(at) = first_over_1 {
                let context = cabac::OVER_2 + set + 4 * is_chroma;
                levels[at] += u32::from(self.cabac.bin(context));
            }
            let hides_sign =
                self.pps.sign_hiding && !self.lossless && found[0] - found[count - 1] > 3;
            let signs = count as u32 - u32::from(hides_sign);
            let signs = self.cabac.bypass_bits(signs) << (16 - signs);
            let mut rice = 0;
            let mut sum = 0;
            for (at, (level, place)) in levels.iter_mut().zip(found).enumerate() {
                let most = match first_over_1 {
                    _ if at >= 8 => 1,
                    Some(first) if at == first => 3,
                    _ => 2,
                };
                if *level == most {
                    *level += self.rest_of_level(rice)?;
                    if *level > 0x8000 {
                        return Err(Error::Corrupt("heic: coefficient too large"));
                    }
                    if *level > 3 << rice {
                        rice = 4.min(rice + 1);
                    }
                }
                sum += *level;
                let mut negative = signs >> (15 - at) & 1 == 1;
                if hides_sign && at == count - 1 {
                    negative = sum % 2 == 1;
                }
                let value = i64::from(*level);
                let value = if negative { -value } else { value };

                let place = usize::from(places[*place]);
                let column = usize::from(across) * 4 + (place & 7);
                let row = down * 4 + (place >> 3);
                let at = row << log2 | column;
                extent = (column.max(extent.0), row.max(extent.1));
                self.coefficients[at] = if self.lossless {
                    value as i32
                } else {
                    let by = scales.map_or(16, |scales| i64::from(scales[at]));
                    let value = (value * by * scale + (1 << (shift - 1))) >> shift;
                    value.clamp(-0x8000, 0x7fff) as i32
                };
            }
        }
        let kind = match (self.lossless, skip) {
            (true, _) => Kind::Lossless,
            (_, true) => Kind::Skip,
            _ if plane == 0 && log2 == 2 => Kind::Sine,
            _ => Kind::Cosine,
        };
        transform::add(
            &mut self.frame.planes[plane],
            (x, y),
            1 << log2,
            &mut self.coefficients,
            extent,
            kind,
        );
        Ok(())
    }

    /// The column and row of the last coefficient, which are the other way
    /// around where the scan is in columns.
    fn last_place(&mut self, log2: u32, is_chroma: bool, swapped: bool) -> (usize, usize) {
        let (offset, shift) = match is_chroma {
            true => (15, log2 - 2),
            false => (3 * (log2 - 2) + ((log2 - 1) >> 2), (log2 + 1) >> 2),
        };
        let mut place = [0u32; 2];
        for (value, start) in place.iter_mut().zip([cabac::LAST_X, cabac::LAST_Y]) {
            while *value < 2 * log2 - 1
                && self
                    .cabac
                    .bin(start + (offset + (*value >> shift)) as usize)
            {
                *value += 1;
            }
        }
        for value in &mut place {
            if *value > 3 {
                let bits = (*value >> 1) - 1;
                *value = ((2 + (*value & 1)) << bits) + self.cabac.bypass_bits(bits);
            }
        }
        let [x, y] = place.map(|value| value as usize);
        if swapped {
            (y, x)
        } else {
            (x, y)
        }
    }

    /// What a level is over the most that its flags can say.
    fn rest_of_level(&mut self, rice: u32) -> Result<u32> {
        let mut ones = 0;
        while self.cabac.bypass() {
            ones += 1;
            if ones > 20 {
                return Err(Error::Corrupt("heic: coefficient too large"));
            }
        }
        Ok(match ones {
            0..=3 => (ones << rice) + self.cabac.bypass_bits(rice),
            _ => {
                let bits = ones - 3;
                (((1 << bits) + 2) << rice) + self.cabac.bypass_bits(bits + rice)
            }
        })
    }
}
