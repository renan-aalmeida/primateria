//! Mapping type 0 (spec 4.2.4 and 4.3): which floor and residue each channel
//! uses, and the square-polar channel coupling.

use primateria_core::{Error, Result};

use crate::bits::{ilog, BitReader};
use crate::codebook::get;

pub(crate) struct Mapping {
    /// (magnitude, angle) channel pairs, in stream order.
    pub coupling: Vec<(usize, usize)>,
    /// The submap of each channel.
    pub mux: Vec<usize>,
    /// The (floor, residue) of each submap.
    pub submaps: Vec<(usize, usize)>,
}

impl Mapping {
    /// `Corrupt("vorbis: bad mapping setup")` for a coupling pair that is not
    /// two distinct channels, a nonzero reserved field, a submap number past
    /// the submap count, or a floor or residue past its count.
    pub(crate) fn parse(
        r: &mut BitReader<'_>,
        channels: usize,
        floors: usize,
        residues: usize,
    ) -> Result<Self> {
        const BAD: Error = Error::Corrupt("vorbis: bad mapping setup");
        let submap_count = if get(r, 1)? == 1 {
            get(r, 4)? as usize + 1
        } else {
            1
        };
        let mut coupling = Vec::new();
        if get(r, 1)? == 1 {
            let bits = ilog(channels as u32 - 1);
            for _ in 0..get(r, 8)? + 1 {
                let magnitude = get(r, bits)? as usize;
                let angle = get(r, bits)? as usize;
                if magnitude == angle || magnitude >= channels || angle >= channels {
                    return Err(BAD);
                }
                coupling.push((magnitude, angle));
            }
        }
        if get(r, 2)? != 0 {
            return Err(BAD);
        }
        let mux = if submap_count > 1 {
            (0..channels)
                .map(|_| match get(r, 4)? as usize {
                    m if m < submap_count => Ok(m),
                    _ => Err(BAD),
                })
                .collect::<Result<_>>()?
        } else {
            vec![0; channels]
        };
        let mut submaps = Vec::with_capacity(submap_count);
        for _ in 0..submap_count {
            get(r, 8)?; // unused time configuration
            let floor = get(r, 8)? as usize;
            let residue = get(r, 8)? as usize;
            if floor >= floors || residue >= residues {
                return Err(BAD);
            }
            submaps.push((floor, residue));
        }
        Ok(Mapping {
            coupling,
            mux,
            submaps,
        })
    }
}

/// Undoes one square-polar coupling step (spec 4.3.5), in place.
pub(crate) fn decouple(magnitude: &mut [f32], angle: &mut [f32]) {
    for (m, a) in magnitude.iter_mut().zip(angle.iter_mut()) {
        let (new_m, new_a) = match (*m > 0.0, *a > 0.0) {
            (true, true) => (*m, *m - *a),
            (true, false) => (*m + *a, *m),
            (false, true) => (*m, *m + *a),
            (false, false) => (*m - *a, *m),
        };
        *m = new_m;
        *a = new_a;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decouple_follows_the_four_spec_cases() {
        let mut m = [2.0, 2.0, -2.0, -2.0, 0.0];
        let mut a = [0.5, -0.5, 0.5, -0.5, 0.0];
        decouple(&mut m, &mut a);
        assert_eq!(m, [2.0, 1.5, -2.0, -1.5, 0.0]);
        assert_eq!(a, [1.5, 2.0, -1.5, -2.0, 0.0]);
    }
}
