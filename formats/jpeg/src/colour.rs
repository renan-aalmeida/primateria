//! Fixed-point YCbCr -> RGB conversion.
//!
//! Decoding uses libjpeg's precomputed 256-entry chroma tables with
//! `SCALEBITS = 16`.

pub(crate) const SCALEBITS: u32 = 16;
const ONE_HALF: i32 = 1 << (SCALEBITS - 1);

const FIX_0_34414: i32 = 22554;
const FIX_0_71414: i32 = 46802;
const FIX_1_40200: i32 = 91881;
const FIX_1_77200: i32 = 116130;

fn clamp8(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}

/// Precomputed YCbCr -> RGB tables, matching libjpeg's `jdcolor.c`.
pub(crate) struct DecodeTables {
    cr_r: [i32; 256],
    cb_b: [i32; 256],
    cr_g: [i32; 256],
    cb_g: [i32; 256],
}

impl DecodeTables {
    pub(crate) fn new() -> Self {
        let mut tables = DecodeTables {
            cr_r: [0; 256],
            cb_b: [0; 256],
            cr_g: [0; 256],
            cb_g: [0; 256],
        };
        for i in 0..256 {
            let x = i as i32 - 128;
            tables.cr_r[i] = (FIX_1_40200 * x + ONE_HALF) >> SCALEBITS;
            tables.cb_b[i] = (FIX_1_77200 * x + ONE_HALF) >> SCALEBITS;
            tables.cr_g[i] = -FIX_0_71414 * x;
            tables.cb_g[i] = -FIX_0_34414 * x + ONE_HALF;
        }
        tables
    }

    pub(crate) fn ycbcr_to_rgb(&self, y: u8, cb: u8, cr: u8) -> [u8; 3] {
        let y = i32::from(y);
        let cb = cb as usize;
        let cr = cr as usize;
        let r = clamp8(y + self.cr_r[cr]);
        let g = clamp8(y + ((self.cb_g[cb] + self.cr_g[cr]) >> SCALEBITS));
        let b = clamp8(y + self.cb_b[cb]);
        [r, g, b]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_clamps_out_of_range_chroma() {
        let tables = DecodeTables::new();
        // Extreme chroma must clamp rather than wrap.
        let high = tables.ycbcr_to_rgb(255, 255, 255);
        assert_eq!(high[0], 255);
        assert_eq!(high[2], 255);
        let low = tables.ycbcr_to_rgb(0, 0, 0);
        assert_eq!(low[0], 0);
        assert_eq!(low[2], 0);
    }
}
