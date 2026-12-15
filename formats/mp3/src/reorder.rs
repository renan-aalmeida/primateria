//! Short-block reordering (ISO/IEC 11172-3 2.4.3.4.8): from band, window,
//! line order to the line-interleaved order the 12-point IMDCT reads.

use crate::bands::SHORT_SIZES;
use crate::sideinfo::Granule;

/// Interleaves the three windows of each short band: window `w`'s line `j`
/// of a band moves to `3 * j + w`. Mixed blocks keep their long part (36
/// lines, 72 at 8 kHz, as in ffmpeg).
pub(crate) fn reorder(xr: &mut [f32; 576], g: &Granule, rate: usize) {
    if g.block_type != 2 {
        return;
    }
    let mut pos = match (g.mixed, rate) {
        (false, _) => 0,
        (true, 8) => 72,
        (true, _) => 36,
    };
    let mut tmp = [0.0f32; 3 * 66];
    for band in g.short_start()..13 {
        let width = usize::from(SHORT_SIZES[rate][band]);
        let span = 3 * width;
        if pos + span > 576 {
            return;
        }
        for j in 0..width {
            for w in 0..3 {
                tmp[3 * j + w] = xr[pos + w * width + j];
            }
        }
        xr[pos..pos + span].copy_from_slice(&tmp[..span]);
        pos += span;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interleaves_windows_per_band() {
        let mut xr = [0.0; 576];
        for (i, v) in xr.iter_mut().enumerate() {
            *v = i as f32;
        }
        let g = Granule {
            block_type: 2,
            ..Granule::default()
        };
        reorder(&mut xr, &g, 0);
        // Band 0 (4 lines per window): w0 0..4, w1 4..8, w2 8..12.
        assert_eq!(&xr[..6], &[0.0, 4.0, 8.0, 1.0, 5.0, 9.0]);
        // Band 1 starts at 12.
        assert_eq!(&xr[12..15], &[12.0, 16.0, 20.0]);
        let mut mixed = [1.0; 576];
        let g = Granule {
            block_type: 2,
            mixed: true,
            ..Granule::default()
        };
        mixed[36] = 2.0;
        mixed[36 + 4] = 3.0;
        reorder(&mut mixed, &g, 0);
        assert_eq!(&mixed[35..38], &[1.0, 2.0, 3.0], "short band 3 is 4 wide");
    }
}
