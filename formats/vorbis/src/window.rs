//! The Vorbis window (spec 4.3.1). `primateria_core::mdct::overlap` adds
//! consecutive blocks with it.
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
}
