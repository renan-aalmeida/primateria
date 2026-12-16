//! MSB-first bit reader and writer.

/// Reads bits most significant first. Reads past the end yield zero bits and
/// still advance `pos`, so a caller compares `pos` with its own limit instead
/// of handling a failure in the middle of a field.
pub(crate) struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        BitReader { data, pos: 0 }
    }

    /// Bits read so far.
    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn seek(&mut self, pos: usize) {
        self.pos = pos;
    }

    /// The next `n` bits, `n <= 32`, as an unsigned value.
    pub fn read(&mut self, n: u32) -> u32 {
        let mut value = 0u64;
        let mut left = n;
        while left > 0 {
            let byte = self.data.get(self.pos / 8).copied().unwrap_or(0);
            let avail = 8 - (self.pos % 8) as u32;
            let take = avail.min(left);
            let bits = (u32::from(byte) >> (avail - take)) & ((1 << take) - 1);
            value = (value << take) | u64::from(bits);
            self.pos += take as usize;
            left -= take;
        }
        value as u32
    }

    pub fn bit(&mut self) -> usize {
        let byte = self.data.get(self.pos / 8).copied().unwrap_or(0);
        let bit = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        usize::from(bit)
    }
}

/// Writes bits most significant first, the encoder's mirror of `BitReader`.
#[derive(Debug, Default)]
pub(crate) struct BitWriter {
    pub bytes: Vec<u8>,
    /// Bits written so far.
    pub len: usize,
}

impl BitWriter {
    /// The low `n` bits of `value`, `n <= 32`.
    pub fn put(&mut self, value: u32, n: u32) {
        for shift in (0..n).rev() {
            if self.len % 8 == 0 {
                self.bytes.push(0);
            }
            let bit = ((value >> shift) & 1) as u8;
            *self.bytes.last_mut().expect("pushed above") |= bit << (7 - self.len % 8);
            self.len += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_across_bytes_and_zero_fills_past_the_end() {
        let mut r = BitReader::new(&[0b1010_1100, 0b0101_0011]);
        assert_eq!(r.read(3), 0b101);
        assert_eq!(r.read(7), 0b011_0001);
        assert_eq!(r.bit(), 0);
        assert_eq!(r.read(5), 0b1_0011);
        assert_eq!(r.pos(), 16);
        assert_eq!(r.read(32), 0);
        assert_eq!(r.pos(), 48);
        r.seek(4);
        assert_eq!(r.read(4), 0b1100);
    }
}
