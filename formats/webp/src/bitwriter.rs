//! LSB-first bit writer mirroring `BitReader`.

/// Writes bits in the same order `BitReader::read_bits` consumes them.
#[derive(Debug, Default, Clone)]
pub(crate) struct BitWriter {
    bytes: Vec<u8>,
    bit_pos: usize,
}

impl BitWriter {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Appends `count` low bits of `value`, least significant bit first.
    pub(crate) fn push_bits(&mut self, value: u32, count: u32) {
        for i in 0..count {
            if self.bit_pos.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let bit = ((value >> i) & 1) as u8;
            if let Some(byte) = self.bytes.last_mut() {
                *byte |= bit << (self.bit_pos % 8);
            }
            self.bit_pos += 1;
        }
    }

    /// Appends a Huffman code most significant bit first.
    pub(crate) fn write_code(&mut self, code: u32, len: u8) {
        for i in (0..len).rev() {
            self.push_bits((code >> u32::from(i)) & 1, 1);
        }
    }

    /// The written bytes; the last one is zero-padded by construction.
    pub(crate) fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bitreader::BitReader;

    #[test]
    fn push_bits_round_trips_through_bit_reader() {
        let mut writer = BitWriter::new();
        let fields = [(2u32, 4u32), (11, 4), (7, 3), (0, 1), (1, 9), (0x15, 5)];
        for &(value, count) in &fields {
            writer.push_bits(value, count);
        }
        let bytes = writer.finish();

        let mut reader = BitReader::new(&bytes);
        for &(value, count) in &fields {
            assert_eq!(reader.read_bits(count).unwrap(), value);
        }
    }

    #[test]
    fn write_code_is_msb_first() {
        // huffman.rs's `decodes_two_bit_canonical_code`: canonical code 2 in two bits.
        let mut writer = BitWriter::new();
        writer.write_code(2, 2);
        assert_eq!(writer.finish(), vec![0x01]);
    }

    #[test]
    fn finish_zero_pads_the_last_byte() {
        let mut writer = BitWriter::new();
        writer.push_bits(1, 1);
        assert_eq!(writer.finish(), vec![0x01]);
    }
}
