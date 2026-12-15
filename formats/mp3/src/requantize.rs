//! Requantization: `sign(is) * |is|^(4/3) * 2^(exponent / 4)` (ISO/IEC
//! 11172-3 2.4.3.4.7), with ffmpeg's per-band exponents.

use std::sync::OnceLock;

use crate::bands::{LONG_START, PRETAB, SHORT_SIZES};
use crate::scalefactors::Scalefactors;
use crate::sideinfo::Granule;

/// The largest quantized value: 15 plus 13 linbits.
const MAX_VALUE: usize = 15 + 8191;

fn pow43() -> &'static [f64] {
    static TABLE: OnceLock<Vec<f64>> = OnceLock::new();
    TABLE.get_or_init(|| {
        (0..=MAX_VALUE)
            .map(|n| (n as f64).powf(4.0 / 3.0))
            .collect()
    })
}

/// `2^(exponent / 4)`.
fn gain(exponent: i32) -> f64 {
    (f64::from(exponent) / 4.0).exp2()
}

/// Turns the quantized lines of one granule into spectral values, in the
/// bitstream order (short blocks are reordered later).
pub(crate) fn requantize(
    quantized: &[i32; 576],
    g: &Granule,
    sf: &Scalefactors,
    rate: usize,
    lsf: bool,
    out: &mut [f32; 576],
) {
    let pow43 = pow43();
    let global = g.global_gain - 210;
    let shift = if g.scalefac_scale { 2 } else { 1 };
    let mut put = |range: std::ops::Range<usize>, exponent: i32| {
        let scale = gain(exponent);
        for i in range {
            let q = quantized[i];
            let magnitude = pow43[(q.unsigned_abs() as usize).min(MAX_VALUE)] * scale;
            out[i] = if q < 0 { -magnitude } else { magnitude } as f32;
        }
    };
    let long_end = g.long_end(lsf);
    for (band, &pretab) in PRETAB.iter().enumerate().take(long_end) {
        let pre = if g.preflag { i32::from(pretab) } else { 0 };
        let start = usize::from(LONG_START[rate][band]);
        let end = usize::from(LONG_START[rate][band + 1]);
        put(
            start..end,
            global - ((i32::from(sf.values[band]) + pre) << shift),
        );
    }
    let mut pos = usize::from(LONG_START[rate][long_end]);
    let mut k = long_end;
    for band in g.short_start()..13 {
        let width = usize::from(SHORT_SIZES[rate][band]);
        for window in 0..3 {
            let exponent =
                global - 8 * g.subblock_gain[window] - (i32::from(sf.values[k]) << shift);
            put(pos..pos + width, exponent);
            pos += width;
            k += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_long_bands_with_scalefactors_and_pretab() {
        let mut quantized = [0; 576];
        quantized[0] = 8;
        quantized[1] = -1;
        quantized[575] = 1;
        let g = Granule {
            global_gain: 210,
            preflag: true,
            scalefac_scale: true,
            ..Granule::default()
        };
        let mut sf = Scalefactors::default();
        sf.values[0] = 1;
        let mut out = [0.0; 576];
        requantize(&quantized, &g, &sf, 0, false, &mut out);
        // 8^(4/3) = 16, halved by one scalefactor step at scalefac_scale.
        assert!((out[0] - 8.0).abs() < 1e-5, "{}", out[0]);
        assert!((out[1] + 0.5).abs() < 1e-6);
        // Band 21: no scalefactor, pretab 0.
        assert!((out[575] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn short_windows_use_subblock_gain() {
        let mut quantized = [1; 576];
        quantized[4] = 0;
        let g = Granule {
            global_gain: 218,
            block_type: 2,
            subblock_gain: [0, 1, 2],
            ..Granule::default()
        };
        let mut out = [0.0; 576];
        requantize(&quantized, &g, &Scalefactors::default(), 0, false, &mut out);
        // Band 0 is 4 lines per window: windows 0, 1, 2 at lines 0, 4, 8.
        assert_eq!(&out[..4], &[4.0; 4]);
        assert_eq!(out[4], 0.0);
        assert_eq!(&out[5..8], &[1.0; 3]);
        assert_eq!(&out[8..12], &[0.25; 4]);
    }
}
