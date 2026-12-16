//! Vorbis bit packing (spec section 2): values are read LSB first, from the
//! low bit of each byte up.

/// Reads past the end give `None`: the spec's end-of-packet condition. After
/// one, every later read also gives `None`.
pub(crate) struct BitReader<'a> {
    data: &'a [u8],
    bit: usize,
}

impl<'a> BitReader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        BitReader { data, bit: 0 }
    }

    /// Reads `n <= 32` bits.
    pub(crate) fn read(&mut self, n: u32) -> Option<u32> {
        debug_assert!(n <= 32);
        let n = n as usize;
        if self.data.len() * 8 - self.bit < n {
            self.bit = self.data.len() * 8;
            return None;
        }
        let mut value = 0u64;
        let mut done = 0;
        while done < n {
            let byte = self.data[self.bit / 8];
            let shift = self.bit % 8;
            let take = (8 - shift).min(n - done);
            let bits = (u64::from(byte) >> shift) & ((1 << take) - 1);
            value |= bits << done;
            done += take;
            self.bit += take;
        }
        Some(value as u32)
    }

    /// The next `n` bits, `1 <= n <= 25`, without advancing; bits past the
    /// end read as zeros.
    pub(crate) fn peek(&self, n: u32) -> u32 {
        let i = self.bit / 8;
        let byte = |k: usize| u32::from(self.data.get(i + k).copied().unwrap_or(0));
        let word = byte(0) | byte(1) << 8 | byte(2) << 16 | byte(3) << 24;
        (word >> (self.bit % 8)) & ((1 << n) - 1)
    }

    /// Advances `n` bits; `n` must not exceed `remaining()`.
    pub(crate) fn skip(&mut self, n: usize) {
        self.bit += n;
    }

    pub(crate) fn bit(&mut self) -> Option<bool> {
        let byte = *self.data.get(self.bit / 8)?;
        let bit = byte >> (self.bit % 8) & 1 == 1;
        self.bit += 1;
        Some(bit)
    }

    /// Forces the end-of-packet condition.
    pub(crate) fn exhaust(&mut self) {
        self.bit = self.data.len() * 8;
    }

    /// Bits not read yet.
    pub(crate) fn remaining(&self) -> usize {
        self.data.len() * 8 - self.bit
    }
}

/// The spec's `ilog`: the position of the highest set bit, counting from 1;
/// 0 for 0.
pub(crate) fn ilog(x: u32) -> u32 {
    32 - x.leading_zeros()
}

/// Packs fields LSB first, for tests that build headers by hand.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct BitWriter {
    pub bytes: Vec<u8>,
    bits: usize,
}

#[cfg(test)]
impl BitWriter {
    pub(crate) fn put(&mut self, value: u32, n: u32) -> &mut Self {
        for i in 0..n {
            if self.bits % 8 == 0 {
                self.bytes.push(0);
            }
            if value >> i & 1 == 1 {
                *self.bytes.last_mut().unwrap() |= 1 << (self.bits % 8);
            }
            self.bits += 1;
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_writer_round_trips() {
        let mut w = BitWriter::default();
        w.put(12, 4).put(7, 3).put(17, 7).put(6969, 13);
        assert_eq!(
            w.bytes,
            [0b1111_1100, 0b0100_1000, 0b1100_1110, 0b0000_0110]
        );
    }

    #[test]
    fn reads_lsb_first_across_bytes() {
        // The spec's section 2.1.6 example: 4 bits of 12, 3 of -1, 7 of 17,
        // 13 of 6969 pack into these bytes.
        let data = [0b1111_1100, 0b0100_1000, 0b1100_1110, 0b0000_0110];
        let mut r = BitReader::new(&data);
        assert_eq!(r.read(4), Some(12));
        assert_eq!(r.read(3), Some(7));
        assert_eq!(r.read(7), Some(17));
        assert_eq!(r.read(13), Some(6969));
        assert_eq!(r.remaining(), 5);
        assert_eq!(r.read(6), None);
        assert_eq!(r.read(1), None, "end-of-packet sticks");
    }

    #[test]
    fn reads_32_bits() {
        let mut r = BitReader::new(&[0x78, 0x56, 0x34, 0x12, 0xFF]);
        assert_eq!(r.read(32), Some(0x1234_5678));
        assert_eq!(r.read(0), Some(0));
        assert_eq!(r.bit(), Some(true));
    }

    #[test]
    fn ilog_matches_the_spec_examples() {
        for (x, want) in [
            (0, 0),
            (1, 1),
            (2, 2),
            (3, 2),
            (4, 3),
            (7, 3),
            (u32::MAX, 32),
        ] {
            assert_eq!(ilog(x), want, "ilog({x})");
        }
    }
}
