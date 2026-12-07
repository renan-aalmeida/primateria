//! The five PNG scanline filters.

use midas_core::{Error, Result};

/// Reverses the per-row filters of `raw` (`filter byte + width * bpp` per row).
/// `Corrupt("png: invalid filter type")` for a filter byte above 4.
pub(crate) fn unfilter(raw: &[u8], width: usize, height: usize, bpp: usize) -> Result<Vec<u8>> {
    let row_len = width
        .checked_mul(bpp)
        .ok_or(Error::Corrupt("png: image too large"))?;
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
    for y in 0..height {
        let start = y * stride;
        let filter = raw[start];
        let src = &raw[start + 1..start + stride];
        let (above, current) = out.split_at_mut(y * row_len);
        let row = &mut current[..row_len];
        let prev = if y == 0 {
            None
        } else {
            Some(&above[(y - 1) * row_len..])
        };
        apply_filter(filter, row, src, prev, bpp)?;
    }
    Ok(out)
}

/// `src` is one filtered row; `row` receives the unfiltered bytes.
pub(crate) fn apply_filter(
    filter: u8,
    row: &mut [u8],
    src: &[u8],
    prev: Option<&[u8]>,
    bpp: usize,
) -> Result<()> {
    match filter {
        0 => row.copy_from_slice(src),
        1 => {
            for i in 0..row.len() {
                let a = left(row, i, bpp);
                row[i] = src[i].wrapping_add(a);
            }
        }
        2 => {
            for i in 0..row.len() {
                let b = above(prev, i);
                row[i] = src[i].wrapping_add(b);
            }
        }
        3 => {
            for i in 0..row.len() {
                let a = u16::from(left(row, i, bpp));
                let b = u16::from(above(prev, i));
                row[i] = src[i].wrapping_add(((a + b) / 2) as u8);
            }
        }
        4 => {
            for i in 0..row.len() {
                let a = left(row, i, bpp);
                let b = above(prev, i);
                let c = up_left(prev, i, bpp);
                row[i] = src[i].wrapping_add(paeth(a, b, c));
            }
        }
        _ => return Err(Error::Corrupt("png: invalid filter type")),
    }
    Ok(())
}

fn left(row: &[u8], i: usize, bpp: usize) -> u8 {
    if i < bpp {
        0
    } else {
        row[i - bpp]
    }
}

fn above(prev: Option<&[u8]>, i: usize) -> u8 {
    prev.and_then(|row| row.get(i)).copied().unwrap_or(0)
}

fn up_left(prev: Option<&[u8]>, i: usize, bpp: usize) -> u8 {
    if i < bpp {
        0
    } else {
        prev.and_then(|row| row.get(i - bpp)).copied().unwrap_or(0)
    }
}

/// The PNG Paeth predictor.
pub(crate) fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let a = i32::from(a);
    let b = i32::from(b);
    let c = i32::from(c);
    let p = a + b - c;
    let pa = (p - a).abs();
    let pb = (p - b).abs();
    let pc = (p - c).abs();
    if pa <= pb && pa <= pc {
        a as u8
    } else if pb <= pc {
        b as u8
    } else {
        c as u8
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
