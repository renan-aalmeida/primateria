//! LSB-first bit writer mirroring `BitReader`.

/// Writes bits in the same order `BitReader::read_bits` consumes them.
#[derive(Debug, Default, Clone)]
pub(crate) struct BitWriter {
    bytes: Vec<u8>,
    /// The `pending_bits` (fewer than 32) low bits not yet in `bytes`.
    pending: u64,
    pending_bits: u32,
}

impl BitWriter {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Appends `count` (at most 32) low bits of `value`, least significant bit first.
    pub(crate) fn push_bits(&mut self, value: u32, count: u32) {
        let value = u64::from(value) & ((1 << count) - 1);
        self.pending |= value << self.pending_bits;
        self.pending_bits += count;
        if self.pending_bits >= 32 {
            self.bytes
                .extend_from_slice(&(self.pending as u32).to_le_bytes());
            self.pending >>= 32;
            self.pending_bits -= 32;
        }
    }

    /// Appends a Huffman code most significant bit first.
    pub(crate) fn write_code(&mut self, code: u32, len: u8) {
        let len = u32::from(len);
        self.push_bits(code.reverse_bits().checked_shr(32 - len).unwrap_or(0), len);
    }

    /// The written bytes; the last one is zero-padded by construction.
    pub(crate) fn finish(mut self) -> Vec<u8> {
        let used = self.pending_bits.div_ceil(8) as usize;
        self.bytes
            .extend_from_slice(&self.pending.to_le_bytes()[..used]);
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
        // 102 bits, so the fields also cross the 32-bit words the writer flushes.
        let fields = [
            (2u32, 4u32),
            (11, 4),
            (7, 3),
            (0, 1),
            (1, 9),
            (0x15, 5),
            (0x5A_5A5A, 23),
            (0xAD_BEEF, 24),
            (0, 0),
            (0xFF_EE11, 24),
            (0x15, 5),
        ];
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
