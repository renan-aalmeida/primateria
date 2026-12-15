//! The Vorbis window (spec 4.3.1) and the overlap-add of consecutive blocks.
//!
//! Each block's left half overlaps the previous block's right half with the
//! slope of the smaller of the two blocks. The block sizes come from the
//! blocks themselves, not from the window flags in the packets; ffmpeg does
//! the same, and the two agree in any valid stream.

use std::f64::consts::FRAC_PI_2;

/// The rising half of a window over `len` samples:
/// `sin(pi/2 * sin^2((i + 1/2) / len * pi/2))`. The falling half is its
/// mirror.
pub(crate) fn slope(len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| {
            let s = ((i as f64 + 0.5) / len as f64 * FRAC_PI_2).sin();
            (FRAC_PI_2 * s * s).sin() as f32
        })
        .collect()
}

/// Writes the `previous.len() / 2 + current.len() / 2` samples between the
/// centres of two blocks: `previous` is the earlier block's right half
/// (n_prev / 2 samples), `current` the new block's left half (n / 2) and
/// `slope` the rising slope for `min(n_prev, n) / 2` samples.
pub(crate) fn overlap(previous: &[f32], current: &[f32], slope: &[f32], out: &mut [f32]) {
    let half = slope.len();
    // Where the overlap starts in each half: past the flat part of the larger
    // block's window.
    let a = previous.len() / 2 - half / 2;
    let b = current.len() / 2 - half / 2;
    out[..a].copy_from_slice(&previous[..a]);
    for i in 0..half {
        out[a + i] = previous[a + i] * slope[half - 1 - i] + current[b + i] * slope[i];
    }
    let start = b + half;
    out[a + half..a + half + b].copy_from_slice(&current[start..]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slopes_are_power_complementary() {
        let w = slope(128);
        for i in 0..128 {
            let sum = w[i] * w[i] + w[127 - i] * w[127 - i];
            assert!((sum - 1.0).abs() < 1e-6, "{i}: {sum}");
        }
    }

    #[test]
    fn overlap_places_the_slope_between_unequal_blocks() {
        let w = slope(4);
        // Long (16) then short (8): 4 + 2 samples, the first 2 flat.
        let previous = [1.0f32; 8];
        let current = [2.0f32; 4];
        let mut out = [0.0f32; 6];
        overlap(&previous, &current, &w, &mut out);
        assert_eq!(out[..2], [1.0, 1.0]);
        for i in 0..4 {
            assert_eq!(out[2 + i], w[3 - i] + 2.0 * w[i]);
        }
        // Short then long: the slope first, then the long block's flat part.
        let previous = [1.0f32; 4];
        let current = [2.0f32; 8];
        overlap(&previous, &current, &w, &mut out);
        for i in 0..4 {
            assert_eq!(out[i], w[3 - i] + 2.0 * w[i]);
        }
        assert_eq!(out[4..], [2.0, 2.0]);
    }
}
