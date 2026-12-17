//! The five PNG scanline filters.

use primateria_core::{Error, Result};

/// Reverses the per-row filters of `raw` (`filter byte + row_len` bytes per row);
/// `bpp` is the filter's left-neighbour distance in bytes.
/// `Corrupt("png: invalid filter type")` for a filter byte above 4.
pub(crate) fn unfilter(raw: &[u8], row_len: usize, height: usize, bpp: usize) -> Result<Vec<u8>> {
    let stride = row_len
        .checked_add(1)
        .ok_or(Error::Corrupt("png: image too large"))?;
    let expected = stride
        .checked_mul(height)
        .ok_or(Error::Corrupt("png: image too large"))?;
    if raw.len() != expected {
        return Err(Error::Corrupt("png: unexpected decompressed size"));
    }

    let mut out = vec![0u8; row_len * height];
    // The filters see zeros above the first row.
    let zeros = vec![0u8; row_len];
    for y in 0..height {
        let start = y * stride;
        let filter = raw[start];
        let src = &raw[start + 1..start + stride];
        let (above, current) = out.split_at_mut(y * row_len);
        let row = &mut current[..row_len];
        let prev = if y == 0 {
            &zeros[..]
        } else {
            &above[(y - 1) * row_len..]
        };
        filter_line(filter, row, src, prev, bpp)?;
    }
    Ok(out)
}

/// `src` is one filtered row; `row` receives the unfiltered bytes; `prev` is the
/// unfiltered row above, `None` for the first row. Kept for the encoder's tests.
#[cfg(test)]
pub(crate) fn apply_filter(
    filter: u8,
    row: &mut [u8],
    src: &[u8],
    prev: Option<&[u8]>,
    bpp: usize,
) -> Result<()> {
    let zeros = vec![0u8; row.len()];
    filter_line(filter, row, src, prev.unwrap_or(&zeros), bpp)
}

/// `src` is one filtered row; `row` receives the unfiltered bytes; `prev` is the
/// unfiltered row above (zeros for the first row).
fn filter_line(filter: u8, row: &mut [u8], src: &[u8], prev: &[u8], bpp: usize) -> Result<()> {
    // A constant stride keeps the left pixel in registers.
    match bpp {
        1 => filter_row::<1>(filter, row, src, prev),
        2 => filter_row::<2>(filter, row, src, prev),
        3 => filter_row::<3>(filter, row, src, prev),
        4 => filter_row::<4>(filter, row, src, prev),
        6 => filter_row::<6>(filter, row, src, prev),
        8 => filter_row::<8>(filter, row, src, prev),
        // The `filter_bpp` of every valid IHDR is one of the above.
        _ => Err(Error::Corrupt("png: invalid bit depth")),
    }
}

/// Rows hold whole pixels: at 8 and 16 bits a row is `width * BPP` bytes, below
/// 8 bits `BPP` is 1.
fn filter_row<const BPP: usize>(filter: u8, row: &mut [u8], src: &[u8], prev: &[u8]) -> Result<()> {
    let src_pixels = src.as_chunks::<BPP>().0;
    let prev_pixels = prev.as_chunks::<BPP>().0;
    let mut left = [0u8; BPP];
    match filter {
        0 => row.copy_from_slice(src),
        1 => {
            for (out, raw) in row.as_chunks_mut::<BPP>().0.iter_mut().zip(src_pixels) {
                for (a, &s) in left.iter_mut().zip(raw) {
                    *a = s.wrapping_add(*a);
                }
                *out = left;
            }
        }
        2 => {
            for ((out, &s), &b) in row.iter_mut().zip(src).zip(prev) {
                *out = s.wrapping_add(b);
            }
        }
        3 => {
            let rows = src_pixels.iter().zip(prev_pixels);
            for (out, (raw, up)) in row.as_chunks_mut::<BPP>().0.iter_mut().zip(rows) {
                for ((a, &s), &b) in left.iter_mut().zip(raw).zip(up) {
                    *a = s.wrapping_add(((u16::from(*a) + u16::from(b)) / 2) as u8);
                }
                *out = left;
            }
        }
        4 => {
            let mut up_left = [0u8; BPP];
            let rows = src_pixels.iter().zip(prev_pixels);
            for (out, (raw, up)) in row.as_chunks_mut::<BPP>().0.iter_mut().zip(rows) {
                for (((a, &s), &b), &c) in left.iter_mut().zip(raw).zip(up).zip(&up_left) {
                    *a = s.wrapping_add(paeth(*a, b, c));
                }
                up_left = *up;
                *out = left;
            }
        }
        _ => return Err(Error::Corrupt("png: invalid filter type")),
    }
    Ok(())
}

/// The PNG Paeth predictor, with the spec's tie order (a, then b, then c).
/// Written as two selects so it compiles without branches: on noisy rows a
/// branch per byte mispredicts.
pub(crate) fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (a16, b16, c16) = (i16::from(a), i16::from(b), i16::from(c));
    // p = a + b - c, so |p - a| = |b - c| and |p - b| = |a - c|.
    let pa = (b16 - c16).abs();
    let pb = (a16 - c16).abs();
    let pc = (a16 + b16 - 2 * c16).abs();
    let (best, value) = if pb < pa { (pb, b) } else { (pa, a) };
    if pc < best {
        c
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unfilter_one(filter: u8, src: &[u8], prev: Option<&[u8]>, bpp: usize) -> Vec<u8> {
        let mut out = vec![0u8; src.len()];
        apply_filter(filter, &mut out, src, prev, bpp).unwrap();
        out
    }

    /// The byte-at-a-time definition from the PNG spec.
    fn reference(filter: u8, src: &[u8], prev: &[u8], bpp: usize) -> Vec<u8> {
        let mut row = vec![0u8; src.len()];
        for i in 0..src.len() {
            let a = if i < bpp { 0 } else { row[i - bpp] };
            let c = if i < bpp { 0 } else { prev[i - bpp] };
            let b = prev[i];
            let predictor = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                _ => paeth(a, b, c),
            };
            row[i] = src[i].wrapping_add(predictor);
        }
        row
    }

    #[test]
    fn every_bpp_matches_the_byte_at_a_time_definition() {
        for bpp in [1, 2, 3, 4, 6, 8] {
            let len = bpp * 7;
            let src: Vec<u8> = (0..len).map(|i| (i * 37 + bpp * 11) as u8).collect();
            let prev: Vec<u8> = (0..len).map(|i| (i * 89 + 7) as u8).collect();
            for filter in 0..=4 {
                for above in [None, Some(&prev[..])] {
                    let zeros = vec![0u8; len];
                    assert_eq!(
                        unfilter_one(filter, &src, above, bpp),
                        reference(filter, &src, above.unwrap_or(&zeros), bpp),
                        "bpp {bpp}, filter {filter}, above {}",
                        above.is_some()
                    );
                }
            }
        }
    }

    #[test]
    fn paeth_matches_the_spec_for_every_input() {
        let spec = |a: u8, b: u8, c: u8| {
            let p = i32::from(a) + i32::from(b) - i32::from(c);
            let (pa, pb, pc) = (
                (p - i32::from(a)).abs(),
                (p - i32::from(b)).abs(),
                (p - i32::from(c)).abs(),
            );
            if pa <= pb && pa <= pc {
                a
            } else if pb <= pc {
                b
            } else {
                c
            }
        };
        for a in 0..=255 {
            for b in 0..=255 {
                for c in 0..=255 {
                    assert_eq!(paeth(a, b, c), spec(a, b, c), "a {a} b {b} c {c}");
                }
            }
        }
    }

    #[test]
    fn filter_none_copies() {
        assert_eq!(unfilter_one(0, &[1, 2, 3], None, 1), vec![1, 2, 3]);
    }

    #[test]
    fn filter_sub_adds_left_pixel() {
        assert_eq!(unfilter_one(1, &[1, 2, 3], None, 1), vec![1, 3, 6]);
    }

    #[test]
    fn filter_up_adds_previous_row() {
        assert_eq!(
            unfilter_one(2, &[1, 2, 3], Some(&[10, 20, 30]), 1),
            vec![11, 22, 33]
        );
    }

    #[test]
    fn filter_average_rounds_down() {
        assert_eq!(
            unfilter_one(3, &[1, 2, 3], Some(&[10, 20, 30]), 1),
            vec![6, 15, 25]
        );
    }

    #[test]
    fn filter_paeth_matches_the_spec() {
        // a=0, b=10, c=0 ⇒ p=10, pa=10, pb=0, pc=10 ⇒ b.
        assert_eq!(
            unfilter_one(4, &[1, 2, 3], Some(&[10, 20, 30]), 1),
            vec![11, 22, 33]
        );
    }

    #[test]
    fn filters_use_bytes_per_pixel_offsets() {
        // bpp = 2: the left neighbour is two bytes back.
        assert_eq!(unfilter_one(1, &[1, 2, 3, 4], None, 2), vec![1, 2, 4, 6]);
    }

    #[test]
    fn unknown_filter_is_corrupt() {
        let mut out = vec![0u8; 1];
        let err = apply_filter(5, &mut out, &[7], None, 1).unwrap_err();
        assert!(matches!(err, Error::Corrupt("png: invalid filter type")));
    }
}
