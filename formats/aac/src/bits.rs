//! MSB-first bit reading.

use primateria_core::{Error, Result};

/// Reads big-endian bit fields.
pub(crate) struct BitReader<'a> {
    data: &'a [u8],
    /// Position in bits from the start of `data`.
    bit: usize,
}

impl<'a> BitReader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        BitReader { data, bit: 0 }
    }

    /// At least the next 57 bits, zeros past the end, from the top down.
    pub(crate) fn peek(&self) -> u64 {
        let tail = self.data.get(self.bit / 8..).unwrap_or_default();
        let bytes = tail.first_chunk::<8>().copied().unwrap_or_else(|| {
            let mut bytes = [0; 8];
            bytes[..tail.len()].copy_from_slice(tail);
            bytes
        });
        u64::from_be_bytes(bytes) << (self.bit % 8)
    }

    /// Goes on by `n` bits, even past the end: see `check`.
    pub(crate) fn skip(&mut self, n: usize) {
        self.bit += n;
    }

    pub(crate) fn align(&mut self) {
        self.bit = self.bit.next_multiple_of(8);
    }

    /// `n` bits, `1 <= n <= 32`; zeros past the end.
    pub(crate) fn read(&mut self, n: usize) -> usize {
        let value = self.peek() >> (64 - n);
        self.skip(n);
        value as usize
    }

    pub(crate) fn flag(&mut self) -> bool {
        self.read(1) == 1
    }

    /// `Corrupt` when more was read than there is.
    pub(crate) fn check(&self) -> Result<()> {
        if self.bit > self.data.len() * 8 {
            return Err(Error::Corrupt("aac: truncated frame"));
        }
        Ok(())
    }
}
