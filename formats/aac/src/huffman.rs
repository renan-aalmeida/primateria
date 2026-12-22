//! Huffman decoding of scale factors and spectral values.

use std::sync::LazyLock;

use crate::bits::BitReader;
use crate::tables::{SCALE_FACTORS, SPECTRAL};

/// The longest codeword, one of the scale factors'.
const LONGEST: u32 = 19;
/// The bits that find a codeword's place in the list.
const FAST: u32 = 9;

/// A complete prefix code. Its codewords, padded with zeros to `LONGEST`
/// bits and sorted, split all the values of that many bits into ranges.
pub(crate) struct Codebook {
    /// For the first `FAST` bits, the first range they may be in.
    start: Vec<u16>,
    /// Where each range ends, and the codeword's length and values.
    ranges: Vec<(u32, u8, [i8; 4])>,
}

impl Codebook {
    fn new(codes: impl Iterator<Item = (u32, u8)>, values: impl Fn(usize) -> [i8; 4]) -> Self {
        let mut ranges: Vec<_> = codes
            .enumerate()
            .map(|(i, (code, len))| ((code + 1) << (LONGEST - u32::from(len)), len, values(i)))
            .collect();
        ranges.sort_unstable_by_key(|range| range.0);
        let first = |bits: u32| ranges.partition_point(|r| r.0 <= bits << (LONGEST - FAST)) as u16;
        Codebook {
            start: (0..1 << FAST).map(first).collect(),
            ranges,
        }
    }

    #[inline]
    pub(crate) fn decode(&self, r: &mut BitReader) -> [i8; 4] {
        let bits = (r.peek() >> (64 - LONGEST)) as u32;
        let mut at = usize::from(self.start[(bits >> (LONGEST - FAST)) as usize]);
        while self.ranges[at].0 <= bits {
            at += 1;
        }
        let (_, len, values) = self.ranges[at];
        r.skip(usize::from(len));
        values
    }
}

/// The scale factor codebook: the first value is a difference, -60 to 60.
pub(crate) static DIFFERENCES: LazyLock<Codebook> = LazyLock::new(|| {
    let (codes, lens) = SCALE_FACTORS;
    let codes = codes.iter().copied().zip(lens.iter().copied());
    Codebook::new(codes, |i| [i as i8 - 60, 0, 0, 0])
});

/// The spectral codebooks 1 to 11.
pub(crate) static SPECTRA: LazyLock<Vec<Codebook>> = LazyLock::new(|| {
    // How many values a codeword holds, how many each can take, and what is
    // subtracted from it.
    let shapes = [
        (4, 3, 1),
        (4, 3, 1),
        (4, 3, 0),
        (4, 3, 0),
        (2, 9, 4),
        (2, 9, 4),
        (2, 8, 0),
        (2, 8, 0),
        (2, 13, 0),
        (2, 13, 0),
        (2, 17, 0),
    ];
    let books = SPECTRAL.iter().zip(shapes);
    books
        .map(|(&(codes, lens), (count, base, offset))| {
            let codes = codes.iter().map(|&code| u32::from(code));
            Codebook::new(codes.zip(lens.iter().copied()), |mut i| {
                let mut values = [0; 4];
                for value in values[..count].iter_mut().rev() {
                    *value = (i % base) as i8 - offset;
                    i /= base;
                }
                values
            })
        })
        .collect()
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_codebook_is_a_complete_prefix_code() {
        let books = SPECTRA.iter().chain([&*DIFFERENCES]);
        for (i, book) in books.enumerate() {
            let mut end = 0;
            for &(next, len, _) in &book.ranges {
                assert_eq!(next - end, 1 << (LONGEST - u32::from(len)), "book {i}");
                end = next;
            }
            assert_eq!(end, 1 << LONGEST, "book {i}");
        }
    }

    #[test]
    fn every_codeword_gives_its_values() {
        for (book, (codes, lens)) in SPECTRA.iter().zip(SPECTRAL) {
            let mut seen = Vec::new();
            for (&code, &len) in codes.iter().zip(lens) {
                let bytes = (u32::from(code) << (32 - u32::from(len))).to_be_bytes();
                let mut r = BitReader::new(&bytes);
                seen.push(book.decode(&mut r));
                assert_eq!(r.peek() >> 32, (bytes_after(&bytes, len)), "length");
            }
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(seen.len(), codes.len());
        }
    }

    /// What `peek` shows in its top 32 bits after `len` bits of `bytes`.
    fn bytes_after(bytes: &[u8; 4], len: u8) -> u64 {
        u64::from(u32::from_be_bytes(*bytes) << len)
    }
}
