//! Bits of a parameter set or slice header.

use primateria_core::{Error, Result};

const TRUNCATED: Error = Error::Corrupt("heic: truncated HEVC data");

/// The payload of a NAL unit: without its header of two bytes, and without the
/// 3 that follows two zeros so that no start code appears.
pub(super) fn payload(unit: &[u8]) -> Vec<u8> {
    let unit = unit.get(2..).unwrap_or_default();
    let mut out = Vec::with_capacity(unit.len());
    let mut zeros = 0;
    for &byte in unit {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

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
        let byte = self.data.get(self.at / 8).ok_or(TRUNCATED)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Ok(bit == 1)
    }

    /// `count` bits, at most 32.
    pub(super) fn bits(&mut self, count: u32) -> Result<u32> {
        (0..count).try_fold(0, |value, _| Ok(value << 1 | u32::from(self.flag()?)))
    }

    pub(super) fn skip(&mut self, count: usize) {
        self.at = self.at.saturating_add(count);
    }

    /// An unsigned Exp-Golomb number.
    pub(super) fn ue(&mut self) -> Result<u32> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            if zeros > 31 {
                return Err(Error::Corrupt("heic: number too large"));
            }
        }
        Ok((1 << zeros) - 1 + self.bits(zeros)?)
    }

    /// An unsigned number of at most `max`.
    pub(super) fn ue_to(&mut self, max: u32) -> Result<u32> {
        match self.ue()? {
            value if value <= max => Ok(value),
            _ => Err(Error::Corrupt("heic: number out of range")),
        }
    }

    /// A signed Exp-Golomb number within `min..=max`.
    pub(super) fn se(&mut self, min: i32, max: i32) -> Result<i32> {
        let value = i64::from(self.ue()?);
        let value = if value % 2 == 1 {
            value / 2 + 1
        } else {
            -(value / 2)
        };
        i32::try_from(value)
            .ok()
            .filter(|value| (min..=max).contains(value))
            .ok_or(Error::Corrupt("heic: number out of range"))
    }

    /// Where the bytes after a header start: past a 1 and the zeros that fill
    /// its byte.
    pub(super) fn aligned(&mut self) -> Result<usize> {
        if !self.flag()? {
            return Err(Error::Corrupt("heic: header alignment"));
        }
        Ok(self.at.div_ceil(8))
    }
}
