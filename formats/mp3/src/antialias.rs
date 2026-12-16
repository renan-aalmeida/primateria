//! Alias reduction butterflies between subbands (ISO/IEC 11172-3
//! 2.4.3.4.10, table B.9 coefficients).

use std::sync::OnceLock;

use crate::sideinfo::Granule;

/// `c_i` of table B.9.
const CI: [f64; 8] = [
    -0.6, -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142, -0.0037,
];

/// `(cs_i, ca_i) = (1, c_i) / sqrt(1 + c_i^2)`.
pub(crate) fn coefficients() -> &'static [(f32, f32); 8] {
    static TABLE: OnceLock<[(f32, f32); 8]> = OnceLock::new();
    TABLE.get_or_init(|| {
        CI.map(|c| {
            let norm = (1.0 + c * c).sqrt();
            ((1.0 / norm) as f32, (c / norm) as f32)
        })
    })
}

/// Long blocks get all 31 subband boundaries; mixed blocks only the one
/// between their two long subbands; short blocks none.
pub(crate) fn antialias(xr: &mut [f32; 576], g: &Granule) {
    let boundaries = match (g.block_type, g.mixed) {
        (2, false) => return,
        (2, true) => 1,
        _ => 31,
    };
    let cs_ca = coefficients();
    for sb in 1..=boundaries {
        let edge = 18 * sb;
        for (i, &(cs, ca)) in cs_ca.iter().enumerate() {
            let lower = xr[edge - 1 - i];
            let upper = xr[edge + i];
            xr[edge - 1 - i] = lower * cs - upper * ca;
            xr[edge + i] = upper * cs + lower * ca;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn butterflies_preserve_energy_and_skip_short_blocks() {
        let mut xr = [0.0; 576];
        xr[17] = 1.0;
        let mut short = xr;
        antialias(
            &mut short,
            &Granule {
                block_type: 2,
                ..Granule::default()
            },
        );
        assert_eq!(short, xr);
        antialias(&mut xr, &Granule::default());
        let (cs, ca) = coefficients()[0];
        assert!((xr[17] - cs).abs() < 1e-7 && (xr[18] - ca).abs() < 1e-7);
        assert!((xr[17] * xr[17] + xr[18] * xr[18] - 1.0).abs() < 1e-6);
    }
}
