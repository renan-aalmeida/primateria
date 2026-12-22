//! Temporal noise shaping: a filter over frequency that shapes a frame's
//! noise in time.

use std::f32::consts::FRAC_PI_2;

use primateria_core::{Error, Result};

use crate::bits::BitReader;
use crate::channel::{Layout, Sequence};
use crate::tables::TNS_BANDS;

pub(crate) struct Filter {
    /// The part of the spectrum it runs over.
    start: usize,
    end: usize,
    /// From the top down.
    downward: bool,
    /// What to take of each of the values before.
    weights: Vec<f32>,
}

/// `tns_data`.
pub(crate) fn parse(r: &mut BitReader, layout: &Layout) -> Result<Vec<Filter>> {
    let short = layout.sequence == Sequence::Short;
    let (windows, count_bits, len_bits, order_bits, most) = if short {
        (8, 1, 4, 3, 7)
    } else {
        (1, 2, 6, 5, 12)
    };
    let reach = TNS_BANDS[usize::from(short)][layout.rate].min(layout.bands);
    let mut filters = Vec::new();
    for window in 0..windows {
        let count = r.read(count_bits);
        let bits = if count > 0 { 3 + r.read(1) } else { 0 };
        let mut top = layout.offsets.len() - 1;
        for _ in 0..count {
            let bottom = top.saturating_sub(r.read(len_bits));
            let order = r.read(order_bits);
            if order > most {
                return Err(Error::Corrupt("aac: TNS order"));
            }
            if order > 0 {
                let downward = r.flag();
                let sent = bits - r.read(1);
                let at = |band: usize| window * 128 + usize::from(layout.offsets[band.min(reach)]);
                filters.push(Filter {
                    start: at(bottom),
                    end: at(top),
                    downward,
                    weights: weights(r, order, bits, sent),
                });
            }
            top = bottom;
        }
    }
    r.check()?;
    Ok(filters)
}

/// The filter's weights from its reflection coefficients, sent in `sent` of
/// the `bits` they were quantized to.
fn weights(r: &mut BitReader, order: usize, bits: usize, sent: usize) -> Vec<f32> {
    let half = (1 << (bits - 1)) as f32;
    let mut weights: Vec<f32> = Vec::with_capacity(order);
    for _ in 0..order {
        let value = r.read(sent) as i32;
        let value = if value >> (sent - 1) == 1 {
            value - (1 << sent)
        } else {
            value
        };
        let steps = if value < 0 { half + 0.5 } else { half - 0.5 };
        let reflection = (value as f32 / steps * FRAC_PI_2).sin();
        let before = weights.clone();
        for (weight, mirrored) in weights.iter_mut().zip(before.iter().rev()) {
            *weight += reflection * mirrored;
        }
        weights.push(reflection);
    }
    weights
}

impl Filter {
    pub(crate) fn apply(&self, spectrum: &mut [f32]) {
        let Some(band) = spectrum.get_mut(self.start..self.end) else {
            return;
        };
        if self.downward {
            band.reverse();
        }
        for i in 0..band.len() {
            let before = band[..i].iter().rev();
            let sum: f32 = before.zip(&self.weights).map(|(v, w)| v * w).sum();
            band[i] -= sum;
        }
        if self.downward {
            band.reverse();
        }
    }
}
