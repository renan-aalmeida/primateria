//! Fixed-point YCbCr <-> RGB conversion.
//!
//! Decoding uses libjpeg's precomputed 256-entry chroma tables with
//! `SCALEBITS = 16`. Encoding copies the forward constants used by the
//! `image` crate's encoder so the luma plane matches the oracle's before the
//! DCT.

pub(crate) const SCALEBITS: u32 = 16;
const ONE_HALF: i32 = 1 << (SCALEBITS - 1);

const FIX_0_34414: i32 = 22554;
const FIX_0_71414: i32 = 46802;
const FIX_1_40200: i32 = 91881;
const FIX_1_77200: i32 = 116130;

// Forward constants, copied from the `image` crate's JPEG encoder.
const C_YR: i32 = 19595;
const C_YG: i32 = 38469;
const C_YB: i32 = 7471;
const C_UR: i32 = 11059;
const C_UG: i32 = 21709;
const C_UB: i32 = 32768;
const C_VR: i32 = 32768;
const C_VG: i32 = 27439;
const C_VB: i32 = 5329;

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

    /// What `(cb, cr)` adds to luma for red, green and blue, so pixels that
    /// share a chroma sample look the tables up once.
    pub(crate) fn chroma(&self, cb: u8, cr: u8) -> [i32; 3] {
        let cb = cb as usize;
        let cr = cr as usize;
        [
            self.cr_r[cr],
            (self.cb_g[cb] + self.cr_g[cr]) >> SCALEBITS,
            self.cb_b[cb],
        ]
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

/// Luma plus the offsets from [`DecodeTables::chroma`], clamped.
pub(crate) fn add_chroma(y: u8, [r, g, b]: [i32; 3]) -> [u8; 3] {
    let y = i32::from(y);
    [clamp8(y + r), clamp8(y + g), clamp8(y + b)]
}

/// RGB -> YCbCr with the same fixed-point constants as `image`'s encoder.
pub(crate) fn rgb_to_ycbcr(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let r = i32::from(r);
    let g = i32::from(g);
    let b = i32::from(b);
    let y = ((C_YR * r + C_YG * g + C_YB * b + ONE_HALF) >> SCALEBITS) as u8;
    let cb = clamp8(((-C_UR * r - C_UG * g + C_UB * b + ONE_HALF) >> SCALEBITS) + 128);
    let cr = clamp8(((C_VR * r - C_VG * g - C_VB * b + ONE_HALF) >> SCALEBITS) + 128);
    (y, cb, cr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_is_within_one() {
        let tables = DecodeTables::new();
        for r in [0u8, 1, 17, 64, 128, 200, 254, 255] {
            for g in [0u8, 33, 128, 255] {
                for b in [0u8, 7, 128, 255] {
                    let (y, cb, cr) = rgb_to_ycbcr(r, g, b);
                    let [rr, gg, bb] = tables.ycbcr_to_rgb(y, cb, cr);
                    for (got, want) in [(rr, r), (gg, g), (bb, b)] {
                        let diff = i32::from(got) - i32::from(want);
                        assert!(diff.abs() <= 1, "{got} vs {want} from ({r},{g},{b})");
                    }
                }
            }
        }
    }

    #[test]
    fn shared_chroma_offsets_match_the_per_pixel_conversion() {
        let tables = DecodeTables::new();
        for cb in 0..=255u8 {
            for cr in 0..=255u8 {
                let offsets = tables.chroma(cb, cr);
                for y in 0..=255u8 {
                    assert_eq!(add_chroma(y, offsets), tables.ycbcr_to_rgb(y, cb, cr));
                }
            }
        }
    }

    #[test]
    fn grey_stays_grey() {
        let tables = DecodeTables::new();
        for value in [0u8, 1, 128, 254, 255] {
            let (y, cb, cr) = rgb_to_ycbcr(value, value, value);
            assert_eq!([tables.ycbcr_to_rgb(y, cb, cr)], [[value; 3]]);
        }
    }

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
