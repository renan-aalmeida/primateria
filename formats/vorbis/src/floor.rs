//! Floor type 1 (spec section 7): a piecewise-linear spectral envelope in a dB
//! scale. Floor type 0 is refused at setup.

use primateria_core::{Error, Result};

use crate::bits::{ilog, BitReader};
use crate::codebook::{get, Codebook};

/// Most X positions a floor may list (spec 7.2.2).
const MAX_VALUES: usize = 65;
const RANGES: [i64; 4] = [256, 128, 86, 64];

struct Class {
    dimensions: usize,
    subclass_bits: u32,
    masterbook: usize,
    subclass_books: Vec<Option<usize>>,
}

pub(crate) struct Floor1 {
    partition_classes: Vec<usize>,
    classes: Vec<Class>,
    multiplier: i64,
    xs: Vec<i64>,
    /// For each X list index from 2 on: its low and high neighbours.
    neighbours: Vec<(usize, usize)>,
    /// X list indices in ascending X order.
    sorted: Vec<usize>,
}

impl Floor1 {
    /// `Corrupt("vorbis: bad floor 1 setup")` for a book index past
    /// `books`, over 65 X positions or two equal ones (which would divide by
    /// zero in `render_point`).
    pub(crate) fn parse(r: &mut BitReader<'_>, books: usize) -> Result<Self> {
        const BAD: Error = Error::Corrupt("vorbis: bad floor 1 setup");
        let book = |index: u32| -> Result<usize> {
            let index = index as usize;
            if index < books {
                Ok(index)
            } else {
                Err(BAD)
            }
        };
        let partitions = get(r, 5)?;
        let partition_classes = (0..partitions)
            .map(|_| get(r, 4).map(|c| c as usize))
            .collect::<Result<Vec<_>>>()?;
        let class_count = partition_classes.iter().max().map_or(0, |&c| c + 1);
        let mut classes = Vec::with_capacity(class_count);
        for _ in 0..class_count {
            let dimensions = get(r, 3)? as usize + 1;
            let subclass_bits = get(r, 2)?;
            let masterbook = if subclass_bits > 0 {
                book(get(r, 8)?)?
            } else {
                0
            };
            let subclass_books = (0..1 << subclass_bits)
                .map(|_| match get(r, 8)? {
                    0 => Ok(None),
                    index => book(index - 1).map(Some),
                })
                .collect::<Result<_>>()?;
            classes.push(Class {
                dimensions,
                subclass_bits,
                masterbook,
                subclass_books,
            });
        }
        let multiplier = i64::from(get(r, 2)?) + 1;
        let range_bits = get(r, 4)?;
        let mut xs = vec![0, 1 << range_bits];
        for &class in &partition_classes {
            for _ in 0..classes[class].dimensions {
                if xs.len() == MAX_VALUES {
                    return Err(BAD);
                }
                xs.push(i64::from(get(r, range_bits)?));
            }
        }
        let mut sorted: Vec<usize> = (0..xs.len()).collect();
        sorted.sort_by_key(|&i| xs[i]);
        if sorted.windows(2).any(|w| xs[w[0]] == xs[w[1]]) {
            return Err(BAD);
        }
        let neighbours = (2..xs.len())
            .map(|i| {
                let low = (0..i).filter(|&j| xs[j] < xs[i]).max_by_key(|&j| xs[j]);
                let high = (0..i).filter(|&j| xs[j] > xs[i]).min_by_key(|&j| xs[j]);
                // X[0] = 0 and X[1] = 2^range_bits bound every other X.
                (low.unwrap_or(0), high.unwrap_or(1))
            })
            .collect();
        Ok(Floor1 {
            partition_classes,
            classes,
            multiplier,
            xs,
            neighbours,
            sorted,
        })
    }

    /// Reads the floor's Y values (spec 7.2.3). `None` when the floor is
    /// unused in this packet, which includes reaching the end of the packet.
    pub(crate) fn decode(&self, r: &mut BitReader<'_>, books: &[Codebook]) -> Option<Vec<i64>> {
        if !r.bit()? {
            return None;
        }
        let range_bits = ilog(RANGES[self.multiplier as usize - 1] as u32 - 1);
        let mut ys = Vec::with_capacity(self.xs.len());
        ys.push(i64::from(r.read(range_bits)?));
        ys.push(i64::from(r.read(range_bits)?));
        for &class in &self.partition_classes {
            let class = &self.classes[class];
            let mut cval = if class.subclass_bits > 0 {
                books[class.masterbook].decode(r)?
            } else {
                0
            };
            let mask = (1 << class.subclass_bits) - 1;
            for _ in 0..class.dimensions {
                let book = class.subclass_books[(cval & mask) as usize];
                cval >>= class.subclass_bits;
                ys.push(match book {
                    Some(book) => i64::from(books[book].decode(r)?),
                    None => 0,
                });
            }
        }
        Some(ys)
    }

    /// Turns decoded Y values into the floor curve over `out` (spec 7.2.4):
    /// amplitude synthesis, then line rendering, then the dB lookup.
    pub(crate) fn render(&self, ys: &[i64], out: &mut [f32]) {
        let range = RANGES[self.multiplier as usize - 1];
        let mut final_y = ys.to_vec();
        let mut used = vec![false; ys.len()];
        used[0] = true;
        used[1] = true;
        for (i, &(low, high)) in (2..ys.len()).zip(&self.neighbours) {
            let predicted = render_point(
                self.xs[low],
                final_y[low],
                self.xs[high],
                final_y[high],
                self.xs[i],
            );
            let val = ys[i];
            let high_room = range - predicted;
            let low_room = predicted;
            let room = 2 * high_room.min(low_room);
            final_y[i] = if val == 0 {
                predicted
            } else {
                used[low] = true;
                used[high] = true;
                used[i] = true;
                if val >= room {
                    if high_room > low_room {
                        val - low_room + predicted
                    } else {
                        predicted - val + high_room - 1
                    }
                } else if val % 2 == 1 {
                    predicted - (val + 1) / 2
                } else {
                    predicted + val / 2
                }
            };
        }
        let n = out.len() as i64;
        let (mut lx, mut ly) = (0, final_y[0] * self.multiplier);
        for &i in &self.sorted[1..] {
            if used[i] {
                let (hx, hy) = (self.xs[i], final_y[i] * self.multiplier);
                render_line(lx, ly, hx, hy, out);
                (lx, ly) = (hx, hy);
            }
        }
        if lx < n {
            render_line(lx, ly, n, ly, out);
        }
    }
}

fn render_point(x0: i64, y0: i64, x1: i64, y1: i64, x: i64) -> i64 {
    let dy = y1 - y0;
    let adx = (x1 - x0).max(1);
    let off = dy.abs() * (x - x0) / adx;
    if dy < 0 {
        y0 - off
    } else {
        y0 + off
    }
}

/// Bresenham from (x0, y0) up to but not including x1, through the dB table;
/// only `x < out.len()` is written, which is the spec's render-then-truncate.
fn render_line(x0: i64, y0: i64, x1: i64, y1: i64, out: &mut [f32]) {
    let dy = y1 - y0;
    let adx = x1 - x0;
    if adx <= 0 {
        return;
    }
    let base = dy / adx;
    let sy = if dy < 0 { base - 1 } else { base + 1 };
    let ady = dy.abs() - base.abs() * adx;
    let (mut y, mut err) = (y0, 0);
    let end = x1.min(out.len() as i64);
    let mut x = x0;
    while x < end {
        out[x as usize] = INVERSE_DB[y.clamp(0, 255) as usize];
        x += 1;
        err += ady;
        if err >= adx {
            err -= adx;
            y += sy;
        } else {
            y += base;
        }
    }
}

/// The spec's `floor1_inverse_dB_table`, 256 steps of 140/256 dB up to 1.0:
/// `exp(0.11512925 * (i - 255) * 140 / 256)` rounded to f32, libvorbis's
/// `fromdB` constant (a rounded ln(10)/20), which its literal table uses.
#[rustfmt::skip]
static INVERSE_DB: [f32; 256] = [
    1.0649863e-7, 1.1341951e-7, 1.2079015e-7, 1.2863978e-7, 1.3699952e-7, 1.4590252e-7,
    1.5538409e-7, 1.6548181e-7, 1.7623576e-7, 1.8768854e-7, 1.998856e-7, 2.1287529e-7,
    2.2670913e-7, 2.4144197e-7, 2.5713223e-7, 2.7384212e-7, 2.9163795e-7, 3.1059022e-7,
    3.307741e-7, 3.5226967e-7, 3.7516213e-7, 3.995423e-7, 4.255068e-7, 4.5315863e-7,
    4.8260745e-7, 5.1397e-7, 5.4737063e-7, 5.829419e-7, 6.208247e-7, 6.611694e-7,
    7.041359e-7, 7.4989464e-7, 7.98627e-7, 8.505263e-7, 9.057983e-7, 9.646621e-7,
    1.0273513e-6, 1.0941144e-6, 1.1652162e-6, 1.2409384e-6, 1.3215816e-6, 1.4074654e-6,
    1.4989305e-6, 1.5963394e-6, 1.7000785e-6, 1.8105592e-6, 1.9282195e-6, 2.053526e-6,
    2.1869757e-6, 2.329098e-6, 2.4804558e-6, 2.6416496e-6, 2.813319e-6, 2.9961443e-6,
    3.1908505e-6, 3.39821e-6, 3.619045e-6, 3.8542307e-6, 4.1047006e-6, 4.371447e-6,
    4.6555283e-6, 4.958071e-6, 5.280274e-6, 5.623416e-6, 5.988857e-6, 6.378047e-6,
    6.7925284e-6, 7.233945e-6, 7.704048e-6, 8.2047e-6, 8.737888e-6, 9.305725e-6,
    9.910463e-6, 1.05545005e-5, 1.1240391e-5, 1.1970856e-5, 1.2748789e-5, 1.3577278e-5,
    1.4459605e-5, 1.5399271e-5, 1.6400003e-5, 1.7465769e-5, 1.8600793e-5, 1.9809577e-5,
    2.1096914e-5, 2.246791e-5, 2.3928002e-5, 2.548298e-5, 2.7139005e-5, 2.8902652e-5,
    3.078091e-5, 3.2781227e-5, 3.4911533e-5, 3.718028e-5, 3.9596467e-5, 4.2169668e-5,
    4.491009e-5, 4.7828602e-5, 5.093677e-5, 5.424693e-5, 5.7772202e-5, 6.152657e-5,
    6.552491e-5, 6.9783084e-5, 7.4317984e-5, 7.914758e-5, 8.429104e-5, 8.976875e-5,
    9.560242e-5, 1.0181521e-4, 1.08431734e-4, 1.15478244e-4, 1.2298267e-4, 1.3097477e-4,
    1.3948625e-4, 1.4855085e-4, 1.5820452e-4, 1.6848555e-4, 1.7943469e-4, 1.9109536e-4,
    2.0351382e-4, 2.167393e-4, 2.3082423e-4, 2.4582449e-4, 2.6179955e-4, 2.7881275e-4,
    2.9693157e-4, 3.1622787e-4, 3.3677815e-4, 3.5866388e-4, 3.8197188e-4, 4.0679457e-4,
    4.3323037e-4, 4.613841e-4, 4.913675e-4, 5.2329927e-4, 5.573062e-4, 5.935231e-4,
    6.320936e-4, 6.731706e-4, 7.16917e-4, 7.635063e-4, 8.1312325e-4, 8.6596457e-4,
    9.2223985e-4, 9.821722e-4, 1.0459992e-3, 1.1139741e-3, 1.1863664e-3, 1.2634633e-3,
    1.3455702e-3, 1.433013e-3, 1.5261382e-3, 1.6253153e-3, 1.7309374e-3, 1.8434235e-3,
    1.9632196e-3, 2.0908006e-3, 2.2266726e-3, 2.3713743e-3, 2.5254795e-3, 2.6895995e-3,
    2.8643848e-3, 3.0505287e-3, 3.248769e-3, 3.4598925e-3, 3.6847359e-3, 3.9241905e-3,
    4.1792067e-3, 4.4507952e-3, 4.740033e-3, 5.048067e-3, 5.3761187e-3, 5.725489e-3,
    6.0975635e-3, 6.4938175e-3, 6.9158226e-3, 7.3652514e-3, 7.843887e-3, 8.353627e-3,
    8.896492e-3, 9.474637e-3, 1.0090352e-2, 1.074608e-2, 1.14444215e-2, 1.2188144e-2,
    1.29801985e-2, 1.3823724e-2, 1.4722068e-2, 1.5678791e-2, 1.6697688e-2, 1.7782796e-2,
    1.8938424e-2, 2.0169148e-2, 2.1479854e-2, 2.2875736e-2, 2.436233e-2, 2.5945531e-2,
    2.7631618e-2, 2.9427275e-2, 3.1339627e-2, 3.337625e-2, 3.554523e-2, 3.7855156e-2,
    4.03152e-2, 4.2935107e-2, 4.572527e-2, 4.869676e-2, 5.186135e-2, 5.523159e-2,
    5.882085e-2, 6.2643364e-2, 6.671428e-2, 7.104975e-2, 7.5666964e-2, 8.058423e-2,
    8.582105e-2, 9.139818e-2, 9.7337745e-2, 1.036633e-1, 1.10399924e-1, 1.17574334e-1,
    1.2521498e-1, 1.3335216e-1, 1.4201812e-1, 1.5124726e-1, 1.6107616e-1, 1.715438e-1,
    1.8269168e-1, 1.9456401e-1, 2.0720789e-1, 2.2067343e-1, 2.3501402e-1, 2.5028655e-1,
    2.6655158e-1, 2.8387362e-1, 3.023213e-1, 3.2196787e-1, 3.4289116e-1, 3.6517414e-1,
    3.8890523e-1, 4.1417846e-1, 4.4109413e-1, 4.697589e-1, 5.0028646e-1, 5.3279793e-1,
    5.674221e-1, 6.042964e-1, 6.4356697e-1, 6.853896e-1, 7.2993004e-1, 7.77365e-1,
    8.278826e-1, 8.8168305e-1, 9.389798e-1, 1.0,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_db_table_is_the_spec_curve() {
        assert_eq!(INVERSE_DB[0], 1.064_986_3e-7);
        assert_eq!(INVERSE_DB[255], 1.0);
        for (i, &v) in INVERSE_DB.iter().enumerate() {
            let want = 10f64.powf((i as f64 - 255.0) * 140.0 / 256.0 / 20.0);
            assert!(
                ((f64::from(v) - want) / want).abs() < 1e-6,
                "{i}: {v} vs {want}"
            );
        }
    }

    #[test]
    fn lines_follow_the_spec_bresenham() {
        let mut out = [0.0f32; 8];
        render_line(0, 10, 8, 14, &mut out);
        let ys: Vec<_> = out
            .iter()
            .map(|v| INVERSE_DB.iter().position(|t| t == v).unwrap())
            .collect();
        assert_eq!(ys, [10, 10, 11, 11, 12, 12, 13, 13]);
        render_line(0, 20, 4, 9, &mut out);
        let ys: Vec<_> = out[..4]
            .iter()
            .map(|v| INVERSE_DB.iter().position(|t| t == v).unwrap())
            .collect();
        assert_eq!(ys, [20, 18, 15, 12]);
        assert_eq!(render_point(0, 10, 8, 14, 3), 11);
        assert_eq!(render_point(0, 20, 4, 9, 3), 12);
    }
}
