//! MSB-first bit reading.

use primateria_core::{Error, Result};

const TRUNCATED: Error = Error::Corrupt("alac: truncated packet");

/// Reads big-endian bit fields.
#[derive(Clone, Copy)]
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

    /// `Corrupt` when more was read than there is.
    pub(crate) fn check(&self) -> Result<()> {
        if self.bit > self.data.len() * 8 {
            return Err(TRUNCATED);
        }
        Ok(())
    }

    /// `n` bits, `n <= 32`.
    pub(crate) fn read(&mut self, n: u32) -> Result<u32> {
        let value = (self.peek() >> 32 >> (32 - n)) as u32;
        self.skip(n as usize);
        self.check()?;
        Ok(value)
    }

    /// `n` bits, `1 <= n <= 32`, as a two's complement value.
    pub(crate) fn read_signed(&mut self, n: u32) -> Result<i32> {
        Ok((self.read(n)? << (32 - n)) as i32 >> (32 - n))
    }
}

/// Writes big-endian bit fields into a byte vector.
#[derive(Default)]
pub(crate) struct BitWriter {
    bytes: Vec<u8>,
    acc: u64,
    /// Bits held in `acc`, always below 8 between calls.
    pending: u32,
}

impl BitWriter {
    /// The low `n` bits of `value`, `n <= 32`.
    pub(crate) fn write(&mut self, value: u32, n: u32) {
        self.acc = self.acc << n | u64::from(value) & ((1 << n) - 1);
        self.pending += n;
        while self.pending >= 8 {
            self.pending -= 8;
            self.bytes.push((self.acc >> self.pending) as u8);
        }
    }

    /// The bytes, the last one filled up with zeros.
    pub(crate) fn finish(mut self) -> Vec<u8> {
        self.write(0, self.pending.wrapping_neg() % 8);
        self.bytes
    }
}
