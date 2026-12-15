//! MSB-first entropy bit reader with `0xFF00` unstuffing and marker handling.

use midas_core::{Error, Result};

/// Reads bits most-significant-bit first from an entropy-coded segment.
///
/// A data byte `0xFF` is always followed by `0x00`; any other byte after
/// `0xFF` is a marker and ends the segment.
pub(crate) struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit_buf: u32,
    bit_count: u32,
}

impl<'a> BitReader<'a> {
    pub(crate) fn new(data: &'a [u8], start: usize) -> Self {
        BitReader {
            data,
            pos: start,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    /// Reads one bit.
    ///
    /// `Corrupt("jpeg: truncated data")` at end of input;
    /// `Corrupt("jpeg: unexpected marker")` when a marker interrupts the bits.
    pub(crate) fn read_bit(&mut self) -> Result<u32> {
        if self.bit_count == 0 {
            self.fill()?;
        }
        self.bit_count -= 1;
        Ok((self.bit_buf >> self.bit_count) & 1)
    }

    /// Reads `count` bits (`0..=16`) into the low bits of the result, MSB first.
    pub(crate) fn read_bits(&mut self, count: u32) -> Result<u32> {
        let mut value = 0u32;
        for _ in 0..count {
            value = (value << 1) | self.read_bit()?;
        }
        Ok(value)
    }

    /// Offset of the next unread byte.
    pub(crate) fn position(&self) -> usize {
        self.pos
    }

    /// Discards the remaining bits of the current byte.
    pub(crate) fn align(&mut self) {
        self.bit_count = 0;
    }

    /// Reads one marker code, skipping any `0xFF` fill bytes.
    ///
    /// `Corrupt("jpeg: truncated data")` at end of input;
    /// `Corrupt("jpeg: unexpected marker")` when the next byte is not `0xFF`.
    pub(crate) fn read_marker(&mut self) -> Result<u8> {
        if self.data.get(self.pos).copied() != Some(0xFF) {
            if self.pos >= self.data.len() {
                return Err(Error::Corrupt("jpeg: truncated data"));
            }
            return Err(Error::Corrupt("jpeg: unexpected marker"));
        }
        while self.data.get(self.pos).copied() == Some(0xFF) {
            self.pos += 1;
        }
        let code = *self
            .data
            .get(self.pos)
            .ok_or(Error::Corrupt("jpeg: truncated data"))?;
        self.pos += 1;
        Ok(code)
    }

    /// Discards padding bits and consumes the restart marker `expected`.
    ///
    /// `Corrupt("jpeg: unexpected marker")` when the marker is not an `RSTn`;
    /// `Corrupt("jpeg: invalid restart marker")` when it is an `RSTn` but not
    /// the one in sequence.
    pub(crate) fn read_restart(&mut self, expected: u8) -> Result<()> {
        self.align();
        let marker = self.read_marker()?;
        if !(0xD0..=0xD7).contains(&marker) {
            return Err(Error::Corrupt("jpeg: unexpected marker"));
        }
        if marker != expected {
            return Err(Error::Corrupt("jpeg: invalid restart marker"));
        }
        Ok(())
    }

    fn fill(&mut self) -> Result<()> {
        let byte = *self
            .data
            .get(self.pos)
            .ok_or(Error::Corrupt("jpeg: truncated data"))?;
        if byte == 0xFF {
            let next = *self
                .data
                .get(self.pos + 1)
                .ok_or(Error::Corrupt("jpeg: truncated data"))?;
            if next != 0x00 {
                return Err(Error::Corrupt("jpeg: unexpected marker"));
            }
            self.pos += 2;
            self.bit_buf = 0xFF;
        } else {
            self.pos += 1;
            self.bit_buf = u32::from(byte);
        }
        self.bit_count = 8;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_msb_first() {
        let mut br = BitReader::new(&[0xB2], 0);
        assert_eq!(br.read_bits(4).unwrap(), 0xB);
        assert_eq!(br.read_bits(4).unwrap(), 0x2);
    }

    #[test]
    fn reads_across_byte_boundaries() {
        let mut br = BitReader::new(&[0xFF, 0x00, 0xF0], 0);
        assert_eq!(br.read_bits(12).unwrap(), 0xFFF);
        assert_eq!(br.read_bits(4).unwrap(), 0x0);
    }

    #[test]
    fn unstuffs_ff00() {
        let mut br = BitReader::new(&[0xFF, 0x00, 0x12], 0);
        assert_eq!(br.read_bits(8).unwrap(), 0xFF);
        assert_eq!(br.read_bits(8).unwrap(), 0x12);
    }

    #[test]
    fn marker_interrupting_bits_is_unexpected() {
        let mut br = BitReader::new(&[0xFF, 0xD9], 0);
        let err = br.read_bits(8).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: unexpected marker")));
    }

    #[test]
    fn truncated_is_an_error() {
        let mut br = BitReader::new(&[], 0);
        let err = br.read_bit().unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: truncated data")));
    }

    #[test]
    fn reads_markers_and_restarts_in_sequence() {
        let data = [0xAB, 0xFF, 0xD0, 0xFF, 0xFF, 0xD1];
        let mut br = BitReader::new(&data, 0);
        assert_eq!(br.read_bits(8).unwrap(), 0xAB);
        br.read_restart(0xD0).unwrap();
        br.read_restart(0xD1).unwrap();
    }

    #[test]
    fn wrong_restart_marker_is_invalid() {
        let data = [0xFF, 0xD1];
        let mut br = BitReader::new(&data, 0);
        let err = br.read_restart(0xD0).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("jpeg: invalid restart marker")
        ));
    }

    #[test]
    fn non_restart_marker_at_restart_is_unexpected() {
        // A marker at a restart boundary that is not RSTn at all is a
        // malformed marker stream, not a restart out of sequence.
        let data = [0xFF, 0xDA];
        let mut br = BitReader::new(&data, 0);
        let err = br.read_restart(0xD0).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: unexpected marker")));
    }

    #[test]
    fn align_discards_partial_byte() {
        let mut br = BitReader::new(&[0xAB], 0);
        assert_eq!(br.read_bits(3).unwrap(), 0b101);
        br.align();
        // The byte was consumed; the next read is truncated.
        assert!(br.read_bit().is_err());
    }
}
