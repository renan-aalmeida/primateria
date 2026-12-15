//! Joint stereo: M/S and intensity stereo (ISO/IEC 11172-3 2.4.3.4.9,
//! 13818-3 2.4.3.2), on the spectrum before short blocks are reordered.

use std::f64::consts::{FRAC_1_SQRT_2, PI};

use crate::bands::{LONG_SIZES, SHORT_SIZES};
use crate::scalefactors::Scalefactors;
use crate::sideinfo::Granule;

/// `(k_left, k_right)` for intensity position `pos`, or `None` for an illegal
/// position (the band is then left to M/S or plain stereo).
///
/// MPEG-1: `t = tan(pos * pi / 12)`, `(t / (1 + t), 1 / (1 + t))` for pos 0-6;
/// 7 and up are illegal. LSF: with `k = 2^(-(scale + 1) / 4)`, odd positions
/// scale the left channel by `k^((pos + 1) / 2)`, even ones the right by
/// `k^(pos / 2)`; a position equal to its field's maximum is illegal.
pub(crate) fn intensity_factors(
    lsf: bool,
    pos: u8,
    illegal: bool,
    scale: u32,
) -> Option<(f32, f32)> {
    if lsf {
        if illegal {
            return None;
        }
        let k = (-f64::from(scale + 1) / 4.0).exp2();
        let factor = k.powi((i32::from(pos) + 1) >> 1) as f32;
        Some(if pos & 1 == 1 {
            (factor, 1.0)
        } else {
            (1.0, factor)
        })
    } else {
        match pos {
            0..=5 => {
                let t = (f64::from(pos) * PI / 12.0).tan();
                Some(((t / (1.0 + t)) as f32, (1.0 / (1.0 + t)) as f32))
            }
            6 => Some((1.0, 0.0)),
            _ => None,
        }
    }
}

/// One stretch of lines that shares an intensity position.
struct Band {
    start: usize,
    len: usize,
    /// Index into the scalefactors of the right channel.
    sf: usize,
    /// Short window, or `None` for a long band.
    window: Option<usize>,
}

/// The right channel's band layout, lowest first: long bands, then each
/// short band's three windows. As in ffmpeg, the top long band (21) and the
/// top short band (12), which carry no scalefactor, reuse the one below.
fn layout(g: &Granule, rate: usize, lsf: bool) -> Vec<Band> {
    let mut bands = Vec::with_capacity(39);
    let mut start = 0;
    let long_end = g.long_end(lsf);
    for band in 0..long_end {
        let len = usize::from(LONG_SIZES[rate][band]);
        bands.push(Band {
            start,
            len,
            sf: band.min(20),
            window: None,
        });
        start += len;
    }
    for band in g.short_start()..13 {
        let len = usize::from(SHORT_SIZES[rate][band]);
        for window in 0..3 {
            let sf = long_end + 3 * (band.min(11) - g.short_start()) + window;
            bands.push(Band {
                start,
                len,
                sf,
                window: Some(window),
            });
            start += len;
        }
    }
    bands
}

fn mid_side(left: &mut [f32], right: &mut [f32]) {
    let scale = FRAC_1_SQRT_2 as f32;
    for (l, r) in left.iter_mut().zip(right.iter_mut()) {
        let (m, s) = (*l, *r);
        *l = (m + s) * scale;
        *r = (m - s) * scale;
    }
}

/// Applies the joint stereo tools that `mode_ext` turns on. `g1` and `sf1`
/// are the right channel's granule and scalefactors, which hold the
/// intensity positions and define the bands, as in ffmpeg.
pub(crate) fn joint(
    left: &mut [f32; 576],
    right: &mut [f32; 576],
    mode_ext: u8,
    g1: &Granule,
    sf1: &Scalefactors,
    rate: usize,
    lsf: bool,
) {
    let ms = mode_ext & 2 != 0;
    if mode_ext & 1 == 0 {
        if ms {
            mid_side(left, right);
        }
        return;
    }
    let scale = g1.scalefac_compress & 1;
    // Intensity applies above the highest non-zero right line: per window
    // for short bands, then for the long bands below them.
    let mut nonzero = [false; 3];
    for band in layout(g1, rate, lsf).iter().rev() {
        let lines = band.start..band.start + band.len;
        let found = match band.window {
            Some(w) => &mut nonzero[w],
            None => {
                nonzero[0] |= nonzero[1] | nonzero[2];
                &mut nonzero[0]
            }
        };
        if !*found && right[lines.clone()].iter().any(|&v| v != 0.0) {
            *found = true;
        }
        let factors = if *found {
            None
        } else {
            intensity_factors(lsf, sf1.values[band.sf], sf1.illegal[band.sf], scale)
        };
        match factors {
            Some((kl, kr)) => {
                for i in lines {
                    let v = left[i];
                    left[i] = v * kl;
                    right[i] = v * kr;
                }
            }
            None if ms => mid_side(&mut left[lines.clone()], &mut right[lines]),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
    }

    #[test]
    fn mpeg1_intensity_positions() {
        assert!(close(
            intensity_factors(false, 0, false, 0).unwrap(),
            (0.0, 1.0)
        ));
        assert!(close(
            intensity_factors(false, 3, false, 0).unwrap(),
            (0.5, 0.5)
        ));
        assert!(close(
            intensity_factors(false, 6, false, 0).unwrap(),
            (1.0, 0.0)
        ));
        assert_eq!(intensity_factors(false, 7, false, 0), None);
        assert_eq!(intensity_factors(false, 15, false, 0), None);
    }

    #[test]
    fn lsf_intensity_positions() {
        let k0 = 2f32.powf(-0.25);
        let k1 = 2f32.powf(-0.5);
        assert!(close(
            intensity_factors(true, 0, false, 0).unwrap(),
            (1.0, 1.0)
        ));
        assert!(close(
            intensity_factors(true, 1, false, 0).unwrap(),
            (k0, 1.0)
        ));
        assert!(close(
            intensity_factors(true, 2, false, 0).unwrap(),
            (1.0, k0)
        ));
        assert!(close(
            intensity_factors(true, 5, false, 1).unwrap(),
            (k1 * k1 * k1, 1.0)
        ));
        assert!(close(
            intensity_factors(true, 4, false, 1).unwrap(),
            (1.0, k1 * k1)
        ));
        assert_eq!(intensity_factors(true, 7, true, 0), None);
    }

    #[test]
    fn intensity_above_the_last_right_line_and_ms_below() {
        let g = Granule::default();
        let mut sf = Scalefactors::default();
        sf.values[..22].copy_from_slice(&[6; 22]);
        sf.values[19] = 7; // illegal: M/S
        let mut left = [1.0f32; 576];
        let mut right = [0.0f32; 576];
        right[100] = 1.0; // band 13 (90..110) at 44.1 kHz
        joint(&mut left, &mut right, 3, &g, &sf, 0, false);
        let s = FRAC_1_SQRT_2 as f32;
        assert!((left[100] - 2.0 * s).abs() < 1e-6 && right[100].abs() < 1e-6);
        assert!((left[0] - s).abs() < 1e-6 && (right[0] - s).abs() < 1e-6);
        assert_eq!((left[110], right[110]), (1.0, 0.0), "band 14: position 6");
        assert!((left[300] - s).abs() < 1e-6, "band 19: illegal, M/S");
        assert_eq!(
            (left[500], right[500]),
            (1.0, 0.0),
            "band 21 reuses band 20"
        );
    }

    #[test]
    fn short_bands_track_each_window() {
        let g = Granule {
            block_type: 2,
            ..Granule::default()
        };
        let mut sf = Scalefactors::default();
        sf.values[..39].copy_from_slice(&[3; 39]);
        let mut left = [1.0f32; 576];
        let mut right = [0.0f32; 576];
        // Band 10 window 1 at 44.1 kHz: lines 3 * 84 + 22 = 274..296.
        right[280] = 1.0;
        joint(&mut left, &mut right, 1, &g, &sf, 0, false);
        let half = |i: usize| (left[i] - 0.5).abs() < 1e-6 && (right[i] - 0.5).abs() < 1e-6;
        assert_eq!(
            (left[280], right[280]),
            (1.0, 1.0),
            "the non-zero band stays plain"
        );
        assert_eq!((left[4], right[4]), (1.0, 0.0), "so does window 1 below it");
        assert!(half(0), "band 0 window 0: intensity");
        assert!(half(300), "band 10 window 2: intensity");
    }
}
