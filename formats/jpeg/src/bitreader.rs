//! MSB-first entropy bit reader with `0xFF00` unstuffing and marker handling.

use primateria_core::{Error, Result};

/// Reads bits most-significant-bit first from an entropy-coded segment.
///
/// A data byte `0xFF` is always followed by `0x00`; any other byte after
/// `0xFF` is a marker and ends the segment. Up to 8 bytes are buffered ahead,
/// so a Huffman table can look at 16 bits at once; past a marker or the end,
/// the look-ahead reads zeros, and only consuming those bits is an error.
pub(crate) struct BitReader<'a> {
    data: &'a [u8],
    /// The next byte to buffer.
    pos: usize,
    /// The low `bit_count` bits are unread, oldest first.
    bit_buf: u64,
    bit_count: u32,
    /// Where buffering began: no byte before it is buffered.
    floor: usize,
    /// Why buffering stopped: the error for reading past what is buffered.
    stop: Option<&'static str>,
}

impl<'a> BitReader<'a> {
    pub(crate) fn new(data: &'a [u8], start: usize) -> Self {
        BitReader {
            data,
            pos: start,
            bit_buf: 0,
            bit_count: 0,
            floor: start,
            stop: None,
        }
    }

    /// Reads one bit.
    ///
    /// `Corrupt("jpeg: truncated data")` at end of input;
    /// `Corrupt("jpeg: unexpected marker")` when a marker interrupts the bits.
    pub(crate) fn read_bit(&mut self) -> Result<u32> {
        let bit = self.peek(1);
        self.consume(1)?;
        Ok(bit)
    }

    /// Reads `count` bits (`0..=16`) into the low bits of the result, MSB first.
    pub(crate) fn read_bits(&mut self, count: u32) -> Result<u32> {
        if count == 0 {
            return Ok(0);
        }
        let value = self.peek(count);
        self.consume(count)?;
        Ok(value)
    }

    /// The next `count` bits (`1..=32`) without consuming them; bits past a
    /// marker or the end read as zeros.
    pub(crate) fn peek(&mut self, count: u32) -> u32 {
        if self.bit_count < count {
            self.fill();
        }
        let mask = (1u64 << count) - 1;
        let bits = if self.bit_count >= count {
            self.bit_buf >> (self.bit_count - count)
        } else {
            self.bit_buf << (count - self.bit_count)
        };
        (bits & mask) as u32
    }

    /// Consumes `count` peeked bits; the error `read_bit` would give when
    /// fewer are left before a marker or the end.
    pub(crate) fn consume(&mut self, count: u32) -> Result<()> {
        if count > self.bit_count {
            return Err(Error::Corrupt(self.stop.unwrap_or("jpeg: truncated data")));
        }
        self.bit_count -= count;
        Ok(())
    }

    /// Offset of the next unread byte.
    pub(crate) fn position(&self) -> usize {
        let mut pos = self.pos;
        for _ in 0..self.bit_count / 8 {
            // A buffered 0xFF came from the two bytes FF 00.
            let stuffed =
                pos >= self.floor + 2 && self.data[pos - 1] == 0x00 && self.data[pos - 2] == 0xFF;
            pos -= if stuffed { 2 } else { 1 };
        }
        pos
    }

    /// Discards the remaining bits of the current byte.
    pub(crate) fn align(&mut self) {
        self.bit_count -= self.bit_count % 8;
    }

    /// Reads one marker code, skipping any `0xFF` fill bytes. Buffered bytes
    /// not yet read go back to the input first.
    ///
    /// `Corrupt("jpeg: truncated data")` at end of input;
    /// `Corrupt("jpeg: unexpected marker")` when the next byte is not `0xFF`.
    pub(crate) fn read_marker(&mut self) -> Result<u8> {
        self.pos = self.position();
        self.bit_count = 0;
        self.stop = None;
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
        self.floor = self.pos;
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

    /// Buffers bytes until more than 56 bits are held, a marker or the end.
    fn fill(&mut self) {
        while self.bit_count <= 56 && self.stop.is_none() {
            let Some(&byte) = self.data.get(self.pos) else {
                self.stop = Some("jpeg: truncated data");
                break;
            };
            if byte == 0xFF {
                match self.data.get(self.pos + 1) {
                    Some(0x00) => self.pos += 2,
                    Some(_) => {
                        self.stop = Some("jpeg: unexpected marker");
                        break;
                    }
                    None => {
                        self.stop = Some("jpeg: truncated data");
                        break;
                    }
                }
            } else {
                self.pos += 1;
            }
            self.bit_buf = (self.bit_buf << 8) | u64::from(byte);
            self.bit_count += 8;
        }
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
    fn peek_reads_zeros_past_a_marker_and_position_unreads_buffered_bytes() {
        let data = [0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD9];
        let mut br = BitReader::new(&data, 0);
        assert_eq!(br.peek(16), 0x12FF);
        assert_eq!(br.read_bits(4).unwrap(), 0x1);
        // The partly read byte counts as read; FF 00 is one byte of input.
        assert_eq!(br.position(), 1);
        assert_eq!(br.read_bits(12).unwrap(), 0x2FF);
        assert_eq!(br.position(), 3);
        assert_eq!(br.read_bits(8).unwrap(), 0x34);
        assert_eq!(br.peek(8), 0);
        let err = br.read_bit().unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: unexpected marker")));
        assert_eq!(br.read_marker().unwrap(), 0xD9);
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
