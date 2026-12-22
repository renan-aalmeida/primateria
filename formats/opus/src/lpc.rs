//! SILK's line spectral frequencies, and the prediction filter they stand for
//! (RFC 6716, section 4.2.7.5).

use crate::fixed::{clip, inverse, mul16, mul16_low, mul32, round, round_wide};
use crate::range::RangeDecoder;
use crate::tables::*;

/// Values the two filters of a frame can have.
pub(crate) const MOST: usize = 16;

/// The codebooks for a filter order of 10 or 16.
pub(crate) struct Codebook {
    pub(crate) order: usize,
    first: &'static [u8],
    centers: &'static [u8],
    weights: &'static [i16],
    select: &'static [u8],
    residual: &'static [[u8; 9]; 8],
    prediction: &'static [u8],
    spacing: &'static [i16],
    /// Q16.
    step: i32,
}

pub(crate) const NB: Codebook = Codebook {
    order: 10,
    first: NLSF_NB_CDF.as_flattened(),
    centers: NLSF_NB.as_flattened(),
    weights: NLSF_NB_WEIGHTS.as_flattened(),
    select: NLSF_NB_SELECT.as_flattened(),
    residual: &NLSF_NB_RESIDUAL_CDF,
    prediction: NLSF_NB_PREDICTION.as_flattened(),
    spacing: &NLSF_NB_SPACING,
    step: 11_796,
};

pub(crate) const WB: Codebook = Codebook {
    order: 16,
    first: NLSF_WB_CDF.as_flattened(),
    centers: NLSF_WB.as_flattened(),
    weights: NLSF_WB_WEIGHTS.as_flattened(),
    select: NLSF_WB_SELECT.as_flattened(),
    residual: &NLSF_WB_RESIDUAL_CDF,
    prediction: NLSF_WB_PREDICTION.as_flattened(),
    spacing: &NLSF_WB_SPACING,
    step: 9830,
};

/// What a frame sends of the frequencies.
#[derive(Clone, Copy, Default)]
pub(crate) struct Sent {
    first: usize,
    residual: [i32; MOST],
}

impl Codebook {
    /// The four bits that choose how frequency `i` is coded.
    fn choice(&self, first: usize, i: usize) -> usize {
        let pair = self.select[first * self.order / 2 + i / 2];
        usize::from(pair >> (i % 2 * 4) & 15)
    }

    pub(crate) fn read(&self, r: &mut RangeDecoder, voiced: bool) -> Sent {
        let table = &self.first[usize::from(voiced) * 32..][..32];
        let mut sent = Sent {
            first: r.symbol(table),
            ..Sent::default()
        };
        const MORE: [u8; 7] = [100, 40, 16, 7, 3, 1, 0];
        for i in 0..self.order {
            let table = &self.residual[self.choice(sent.first, i) >> 1];
            let mut value = r.symbol(table) as i32;
            if value == 0 {
                value -= r.symbol(&MORE) as i32;
            } else if value == 8 {
                value += r.symbol(&MORE) as i32;
            }
            sent.residual[i] = value - 4;
        }
        sent
    }

    /// The frequencies, Q15.
    pub(crate) fn frequencies(&self, sent: &Sent) -> [i32; MOST] {
        let order = self.order;
        let mut out = [0; MOST];
        let mut above = 0;
        for i in (0..order).rev() {
            let table = self.choice(sent.first, i) & 1;
            // The last frequency has no other above it: `above` is 0.
            let weight = self.prediction.get(i + table * (order - 1));
            let predicted = (above * weight.map_or(0, |&w| i32::from(w))) >> 8;
            let value = sent.residual[i] << 10;
            // Towards 0 by a tenth of a step.
            let value = value - value.signum() * 102;
            above = predicted + mul16(value, self.step);
            let at = sent.first * order + i;
            let base = i32::from(self.centers[at]) << 7;
            let value = base + (above << 14) / i32::from(self.weights[at]);
            out[i] = value.clamp(0, 0x7FFF);
        }
        self.spread(&mut out[..order]);
        out
    }

    /// Moves frequencies that are too close apart.
    fn spread(&self, values: &mut [i32]) {
        let order = values.len();
        let space = |i: usize| i32::from(self.spacing[i]);
        for _ in 0..20 {
            // The gap that lacks the most, and what it lacks.
            let gap = |i: usize| {
                let below = if i > 0 { values[i - 1] } else { 0 };
                let above = if i < order { values[i] } else { 1 << 15 };
                above - below - space(i)
            };
            let (at, lack) = (0..=order)
                .map(|i| (i, gap(i)))
                .min_by_key(|&(_, lack)| lack)
                .unwrap_or_default();
            if lack >= 0 {
                return;
            }
            if at == 0 {
                values[0] = space(0);
            } else if at == order {
                values[order - 1] = (1 << 15) - space(order);
            } else {
                let half = space(at) >> 1;
                let least = (0..at).map(space).sum::<i32>() + half;
                let most = (1 << 15) - (at + 1..=order).map(space).sum::<i32>() - half;
                let center = round(values[at - 1] + values[at], 1);
                // The reference's limit, which does not need least <= most.
                let center = if least > most {
                    center.clamp(most, least)
                } else {
                    center.clamp(least, most)
                };
                values[at - 1] = center - half;
                values[at] = values[at - 1] + space(at);
            }
        }
        values.sort_unstable();
        let mut least = 0;
        for (i, value) in values.iter_mut().enumerate() {
            *value = (*value).max((least + space(i)).min(0x7FFF));
            least = *value;
        }
        let mut most = 1 << 15;
        for (i, value) in values.iter_mut().enumerate().rev() {
            *value = (*value).min(most - space(i + 1));
            most = *value;
        }
    }
}

/// The prediction filter, Q12, for `frequencies`.
pub(crate) fn filter(frequencies: &[i32]) -> [i16; MOST] {
    let order = frequencies.len();
    let places: &[usize] = match order {
        10 => &[0, 9, 6, 3, 4, 5, 8, 1, 2, 7],
        _ => &[0, 15, 8, 7, 4, 11, 12, 3, 2, 13, 10, 5, 6, 9, 14, 1],
    };
    // 2 cos(pi f), Q16, in the order that rounds the least.
    let mut cosines = [0; MOST];
    for (&place, &f) in places.iter().zip(frequencies) {
        let (at, part) = ((f >> 8) as usize, f & 0xFF);
        let here = i32::from(COSINE[at]);
        let next = i32::from(COSINE[at + 1]);
        cosines[place] = round((here << 8) + (next - here) * part, 4);
    }
    let half = order / 2;
    let even = polynomial(&cosines, 0, half);
    let odd = polynomial(&cosines, 1, half);
    // Q17.
    let mut wide = [0i32; MOST];
    for k in 0..half {
        let sum = even[k + 1].wrapping_add(even[k]);
        let difference = odd[k + 1].wrapping_sub(odd[k]);
        wide[k] = difference.wrapping_neg().wrapping_sub(sum);
        wide[order - 1 - k] = difference.wrapping_sub(sum);
    }
    let wide = &mut wide[..order];
    let mut out = fit(wide);
    for i in 0..16 {
        if stable(&out[..order]) {
            break;
        }
        widen(wide, 65_536 - (2 << i));
        for (out, &wide) in out.iter_mut().zip(&*wide) {
            *out = round(wide, 5) as i16;
        }
    }
    out
}

/// The product of `1 - c z + z^2` for every other cosine from `start`.
fn polynomial(cosines: &[i32; MOST], start: usize, half: usize) -> [i32; MOST / 2 + 1] {
    let mut out = [0i32; MOST / 2 + 1];
    let product = |a: i32, b: i32| round_wide(i64::from(a) * i64::from(b), 16) as i32;
    out[0] = 1 << 16;
    out[1] = -cosines[start];
    for k in 1..half {
        let c = cosines[start + 2 * k];
        out[k + 1] = (out[k - 1] << 1).wrapping_sub(product(c, out[k]));
        for n in (2..=k).rev() {
            let change = out[n - 2].wrapping_sub(product(c, out[n - 1]));
            out[n] = out[n].wrapping_add(change);
        }
        out[1] = out[1].wrapping_sub(c);
    }
    out
}

/// Q17 to Q12, widening the filter's bandwidth until it fits.
fn fit(wide: &mut [i32]) -> [i16; MOST] {
    let mut out = [0; MOST];
    for _ in 0..10 {
        let mut most = 0;
        let mut at = 0;
        for (k, value) in wide.iter().enumerate() {
            let value = value.wrapping_abs();
            if value > most {
                (most, at) = (value, k as i32);
            }
        }
        let most = round(most, 5);
        if most <= 0x7FFF {
            for (out, &wide) in out.iter_mut().zip(&*wide) {
                *out = round(wide, 5) as i16;
            }
            return out;
        }
        let most = most.min(163_838);
        let chirp = 65_470 - ((most - 0x7FFF) << 14) / ((most * (at + 1)) >> 2);
        widen(wide, chirp);
    }
    for (out, wide) in out.iter_mut().zip(wide) {
        *out = clip(round(*wide, 5));
        *wide = i32::from(*out) << 5;
    }
    out
}

/// Scales value `k` by `chirp^(k + 1)`, Q16.
fn widen(values: &mut [i32], mut chirp: i32) {
    let less = chirp - 65_536;
    for value in values {
        *value = mul16(chirp, *value);
        chirp += round(chirp.wrapping_mul(less), 16);
    }
}

/// Whether the filter does not grow without end.
fn stable(filter: &[i16]) -> bool {
    const LIMIT: u32 = 16_773_022;
    if filter.iter().map(|&a| i32::from(a)).sum::<i32>() >= 4096 {
        return false;
    }
    // Q24.
    let mut a = [0i32; MOST];
    for (a, &value) in a.iter_mut().zip(filter) {
        *a = i32::from(value) << 12;
    }
    let mut gain = 1 << 30;
    for k in (0..filter.len()).rev() {
        if a[k].unsigned_abs() > LIMIT {
            return false;
        }
        let reflection = -(a[k] << 7);
        let rest = (1 << 30) - mul32(reflection, reflection);
        gain = mul32(gain, rest) << 2;
        if gain < 107_374 {
            return false;
        }
        if k == 0 {
            break;
        }
        let shift = 32 - rest.leading_zeros();
        let factor = i64::from(inverse(rest, shift as i32 + 30));
        let step = |a: i32, b: i32| {
            let product = round_wide(i64::from(b) * i64::from(reflection), 31) as i32;
            let value = i64::from(a.saturating_sub(product));
            i32::try_from(round_wide(value.wrapping_mul(factor), shift))
        };
        for n in 0..k.div_ceil(2) {
            let (low, high) = (a[n], a[k - 1 - n]);
            match (step(low, high), step(high, low)) {
                (Ok(first), Ok(second)) => (a[n], a[k - 1 - n]) = (first, second),
                _ => return false,
            }
        }
    }
    true
}

/// What `filter` does not predict of `input`: `out[order..]`.
pub(crate) fn residual(out: &mut [i16], input: &[i16], filter: &[i16]) {
    let order = filter.len();
    for i in order..input.len() {
        let mut sum = 0i32;
        for (&a, &v) in filter.iter().zip(input[i - order..i].iter().rev()) {
            sum = sum.wrapping_add(i32::from(a) * i32::from(v));
        }
        let rest = (i32::from(input[i]) << 12).wrapping_sub(sum);
        out[i] = clip(round(rest, 12));
    }
}

/// One step of the synthesis filter: what `filter` predicts from `past`, the
/// newest last, Q10.
pub(crate) fn predict(past: &[i32], filter: &[i16]) -> i32 {
    let mut sum = filter.len() as i32 >> 1;
    for (&a, &v) in filter.iter().zip(past.iter().rev()) {
        sum = sum.wrapping_add(mul16_low(v, i32::from(a)));
    }
    sum
}
