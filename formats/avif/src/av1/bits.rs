//! Bits of a header.

use primateria_core::{Error, Result};

pub(super) struct Bits<'a> {
    data: &'a [u8],
    /// In bits.
    at: usize,
}

impl<'a> Bits<'a> {
    pub(super) fn new(data: &'a [u8]) -> Self {
        Bits { data, at: 0 }
    }

    pub(super) fn flag(&mut self) -> Result<bool> {
        let missing = Error::Corrupt("avif: truncated AV1 header");
        let byte = self.data.get(self.at / 8).ok_or(missing)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Ok(bit == 1)
    }

    /// `count` bits, at most 32.
    pub(super) fn bits(&mut self, count: u32) -> Result<u32> {
        (0..count).try_fold(0, |value, _| Ok(value << 1 | u32::from(self.flag()?)))
    }

    /// The same for places in lists and sizes.
    pub(super) fn size(&mut self, count: u32) -> Result<usize> {
        Ok(self.bits(count)? as usize)
    }

    /// `count` bits of which the first is the sign.
    pub(super) fn signed(&mut self, count: u32) -> Result<i32> {
        let value = self.bits(count)? as i32;
        Ok(value << (32 - count) >> (32 - count))
    }

    /// A number below `end`, which takes one bit less if it is low.
    pub(super) fn below(&mut self, end: usize) -> Result<usize> {
        let bits = end.ilog2() + 1;
        let short = (1 << bits) - end;
        let value = self.size(bits - 1)?;
        if value < short {
            return Ok(value);
        }
        Ok(value * 2 - short + self.size(1)?)
    }

    /// What is left from the next whole byte on.
    pub(super) fn rest(&self) -> &'a [u8] {
        self.data.get(self.at.div_ceil(8)..).unwrap_or_default()
    }
}
