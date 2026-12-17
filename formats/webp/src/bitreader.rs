use primateria_core::{Error, Result};

/// Reads bits LSB-first inside each byte, little-endian across bytes.
/// `read_bits(n)` yields the first stream bit as bit 0 of the result.
#[derive(Debug, Clone)]
pub(crate) struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        BitReader { data, bit_pos: 0 }
    }

    /// `count == 0` ⇒ `Ok(0)` without consuming.
    /// `count > 24` ⇒ `Corrupt("webp: bit count out of range")` (internal invariant).
    /// Past end of input ⇒ `Corrupt("webp: truncated bitstream")`.
    pub(crate) fn read_bits(&mut self, count: u32) -> Result<u32> {
        if count == 0 {
            return Ok(0);
        }
        if count > 24 {
            return Err(Error::Corrupt("webp: bit count out of range"));
        }
        let mut value = 0u32;
        for i in 0..count {
            let byte = self
                .data
                .get(self.bit_pos >> 3)
                .ok_or(Error::Corrupt("webp: truncated bitstream"))?;
            let bit = (byte >> (self.bit_pos & 7)) & 1;
            value |= u32::from(bit) << i;
            self.bit_pos += 1;
        }
        Ok(value)
    }

    /// Absolute bit offset consumed so far; used by tests and by nothing else.
    #[cfg(test)]
    pub(crate) fn bit_position(&self) -> usize {
        self.bit_pos
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_bits_is_lsb_first() {
        // 0xB2 = 0b1011_0010: low nibble 0b0010 = 2, high nibble 0b1011 = 11.
        let mut br = BitReader::new(&[0xB2]);
        assert_eq!(br.read_bits(4).unwrap(), 2);
        assert_eq!(br.read_bits(4).unwrap(), 11);
    }

    #[test]
    fn read_bits_spans_byte_boundary() {
        let mut br = BitReader::new(&[0xFF, 0x00]);
        assert_eq!(br.read_bits(4).unwrap(), 15);
        assert_eq!(br.read_bits(4).unwrap(), 15);
        assert_eq!(br.read_bits(4).unwrap(), 0);
        assert_eq!(br.read_bits(4).unwrap(), 0);
    }

    #[test]
    fn read_bits_zero_reads_nothing() {
        let mut br = BitReader::new(&[0xFF]);
        let before = br.bit_position();
        assert_eq!(br.read_bits(0).unwrap(), 0);
        assert_eq!(br.bit_position(), before);
    }

    #[test]
    fn read_bits_past_end_is_corrupt() {
        let mut br = BitReader::new(&[0xFF]);
        let err = br.read_bits(9).unwrap_err();
        assert!(matches!(err, Error::Corrupt("webp: truncated bitstream")));
    }

    #[test]
    fn bit_position_tracks_consumed_bits() {
        let mut br = BitReader::new(&[0xFF, 0xFF]);
        br.read_bits(3).unwrap();
        br.read_bits(6).unwrap();
        assert_eq!(br.bit_position(), 9);
    }

    #[test]
    fn too_many_bits_is_corrupt() {
        let mut br = BitReader::new(&[0xFF, 0xFF, 0xFF, 0xFF]);
        let err = br.read_bits(25).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("webp: bit count out of range")
        ));
    }
}
