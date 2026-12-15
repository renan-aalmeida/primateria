//! Boolean entropy decoder, RFC 6386 section 7.

/// Reads one byte at a time when the 8-bit decision window runs dry, like libwebp.
#[derive(Debug, Clone)]
pub(crate) struct BoolDecoder<'a> {
    data: &'a [u8],
    pos: usize,
    value: u32,
    /// Bits buffered in `value` below the 8-bit decision window.
    bits: i32,
    /// Range minus one; 127..=254 between decisions.
    range: u32,
    eof: bool,
}

impl<'a> BoolDecoder<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        BoolDecoder {
            data,
            pos: 0,
            value: 0,
            bits: -8,
            range: 254,
            eof: false,
        }
    }

    /// True once a decision needed bytes past the end: the partition is truncated.
    pub(crate) fn eof(&self) -> bool {
        self.eof
    }

    pub(crate) fn read_bool(&mut self, prob: u8) -> bool {
        if self.bits < 0 {
            // Past the end the stream reads as zeros; callers turn `eof` into an error.
            let byte = match self.data.get(self.pos) {
                Some(&byte) => {
                    self.pos += 1;
                    byte
                }
                None => {
                    self.eof = true;
                    0
                }
            };
            self.value = (self.value << 8) | u32::from(byte);
            self.bits += 8;
        }
        // `bits` is 0..=7 here: one byte always refills a window short by at most 7 bits.
        let bits = self.bits as u32;
        let split = (self.range * u32::from(prob)) >> 8;
        let bit = (self.value >> bits) > split;
        let range = if bit {
            self.value -= (split + 1) << bits;
            self.range - split
        } else {
            split + 1
        };
        // `range` is 1..=255; shift it back into 128..=255.
        let shift = range.leading_zeros() - 24;
        self.range = (range << shift) - 1;
        self.bits -= shift as i32;
        bit
    }

    /// `bits`-bit unsigned literal, most significant bit first (`L(n)` in the RFC).
    pub(crate) fn read_literal(&mut self, bits: u32) -> u32 {
        let mut value = 0;
        for _ in 0..bits {
            value = (value << 1) | u32::from(self.read_bool(128));
        }
        value
    }

    pub(crate) fn read_flag(&mut self) -> bool {
        self.read_bool(128)
    }

    /// Flag, then a `bits`-bit magnitude and a sign bit; 0 when the flag is clear.
    pub(crate) fn read_optional_signed(&mut self, bits: u32) -> i32 {
        if !self.read_flag() {
            return 0;
        }
        let magnitude = self.read_literal(bits) as i32;
        if self.read_flag() {
            -magnitude
        } else {
            magnitude
        }
    }
}

/// RFC 6386 section 7.3 encoder, for building test streams.
#[cfg(test)]
pub(crate) struct BoolEncoder {
    output: Vec<u8>,
    range: u32,
    bottom: u32,
    bit_count: i32,
}

#[cfg(test)]
impl BoolEncoder {
    pub(crate) fn new() -> Self {
        BoolEncoder {
            output: Vec::new(),
            range: 255,
            bottom: 0,
            bit_count: 24,
        }
    }

    fn add_one_to_output(&mut self) {
        for byte in self.output.iter_mut().rev() {
            if *byte == 255 {
                *byte = 0;
            } else {
                *byte += 1;
                return;
            }
        }
    }

    pub(crate) fn write_bool(&mut self, prob: u8, bit: bool) {
        let split = 1 + (((self.range - 1) * u32::from(prob)) >> 8);
        if bit {
            self.bottom = self.bottom.wrapping_add(split);
            self.range -= split;
        } else {
            self.range = split;
        }
        while self.range < 128 {
            self.range <<= 1;
            if self.bottom & (1 << 31) != 0 {
                self.add_one_to_output();
            }
            self.bottom <<= 1;
            self.bit_count -= 1;
            if self.bit_count == 0 {
                self.output.push((self.bottom >> 24) as u8);
                self.bottom &= (1 << 24) - 1;
                self.bit_count = 8;
            }
        }
    }

    pub(crate) fn write_literal(&mut self, bits: u32, value: u32) {
        for i in (0..bits).rev() {
            self.write_bool(128, (value >> i) & 1 == 1);
        }
    }

    pub(crate) fn finish(mut self) -> Vec<u8> {
        let mut c = self.bit_count;
        let mut v = self.bottom;
        if c < 32 && v & (1 << (32 - c)) != 0 {
            self.add_one_to_output();
        }
        v <<= c & 7;
        c >>= 3;
        while c > 0 {
            v <<= 8;
            c -= 1;
        }
        for _ in 0..4 {
            self.output.push((v >> 24) as u8);
            v <<= 8;
        }
        self.output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic (prob, bit) pairs skewed so both likely and unlikely bits occur.
    fn sequence(len: usize) -> Vec<(u8, bool)> {
        let mut state = 0x1234_5678u32;
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let prob = (state & 0xff) as u8 | 1;
                let bit = ((state >> 8) & 0xff) as u8 >= prob;
                (prob, bit)
            })
            .collect()
    }

    #[test]
    fn decodes_what_the_rfc_encoder_wrote() {
        let pairs = sequence(5000);
        let mut enc = BoolEncoder::new();
        for &(prob, bit) in &pairs {
            enc.write_bool(prob, bit);
        }
        let bytes = enc.finish();
        let mut dec = BoolDecoder::new(&bytes);
        for (i, &(prob, bit)) in pairs.iter().enumerate() {
            assert_eq!(dec.read_bool(prob), bit, "bool {i}");
        }
        assert!(!dec.eof());
    }

    #[test]
    fn literals_and_signed_values_round_trip() {
        let mut enc = BoolEncoder::new();
        enc.write_literal(7, 93);
        enc.write_bool(128, true); // flag
        enc.write_literal(4, 9);
        enc.write_bool(128, true); // negative
        enc.write_bool(128, false); // absent value
        let bytes = enc.finish();
        let mut dec = BoolDecoder::new(&bytes);
        assert_eq!(dec.read_literal(7), 93);
        assert_eq!(dec.read_optional_signed(4), -9);
        assert_eq!(dec.read_optional_signed(4), 0);
    }

    #[test]
    fn reading_past_the_end_sets_eof_without_panicking() {
        let mut dec = BoolDecoder::new(&[0x80]);
        for _ in 0..64 {
            dec.read_bool(200);
        }
        assert!(dec.eof());

        let mut empty = BoolDecoder::new(&[]);
        empty.read_bool(1);
        assert!(empty.eof());
    }

    #[test]
    fn hostile_bytes_never_panic() {
        let bytes = [0xff; 32];
        let mut dec = BoolDecoder::new(&bytes);
        for prob in 0..=255u8 {
            dec.read_bool(prob);
            dec.read_bool(255 - prob);
        }
    }
}
