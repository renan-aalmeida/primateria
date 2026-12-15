//! MSB-first bit reading and writing, and the two frame CRCs.

use midas_core::{Error, Result};

const TRUNCATED: Error = Error::Corrupt("flac: truncated data");

/// Reads big-endian bit fields; every read past the end is `TRUNCATED`.
pub(crate) struct BitReader<'a> {
    data: &'a [u8],
    /// Position in bits from the start of `data`.
    bit: usize,
}

impl<'a> BitReader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        BitReader { data, bit: 0 }
    }

    /// The whole input, read or not.
    pub(crate) fn data(&self) -> &'a [u8] {
        self.data
    }

    /// Bytes consumed, counting a partly read byte.
    pub(crate) fn byte_pos(&self) -> usize {
        self.bit.div_ceil(8)
    }

    pub(crate) fn at_end(&self) -> bool {
        self.bit >= self.data.len() * 8
    }

    pub(crate) fn align(&mut self) {
        self.bit = self.byte_pos() * 8;
    }

    /// `n` bits, `n <= 64`, as an unsigned value.
    pub(crate) fn read(&mut self, n: u32) -> Result<u64> {
        if self.bit + n as usize > self.data.len() * 8 {
            return Err(Error::Corrupt("flac: truncated data"));
        }
        let mut value = 0u64;
        let mut left = n;
        while left > 0 {
            let byte = u64::from(self.data[self.bit / 8]);
            let avail = 8 - (self.bit % 8) as u32;
            let take = avail.min(left);
            let bits = (byte >> (avail - take)) & ((1 << take) - 1);
            value = (value << take) | bits;
            self.bit += take as usize;
            left -= take;
        }
        Ok(value)
    }

    /// `n` bits, `n <= 64`, as a two's complement value; 0 when `n == 0`.
    pub(crate) fn read_signed(&mut self, n: u32) -> Result<i64> {
        let value = self.read(n)?;
        if n == 0 {
            return Ok(0);
        }
        Ok(((value << (64 - n)) as i64) >> (64 - n))
    }

    /// The count of 0 bits before the next 1 bit, which is consumed;
    /// `Corrupt(too_long)` once the count passes `max`.
    pub(crate) fn read_unary(&mut self, max: u32, too_long: &'static str) -> Result<u32> {
        let mut count = 0u64;
        loop {
            let byte = *self.data.get(self.bit / 8).ok_or(TRUNCATED)?;
            let used = (self.bit % 8) as u32;
            let rest = byte << used;
            let zeros = if rest == 0 {
                8 - used
            } else {
                rest.leading_zeros()
            };
            count += u64::from(zeros);
            if count > u64::from(max) {
                return Err(Error::Corrupt(too_long));
            }
            self.bit += zeros as usize;
            if rest != 0 {
                self.bit += 1;
                return Ok(count as u32);
            }
        }
    }
}

/// Writes big-endian bit fields into a byte vector.
#[derive(Default)]
pub(crate) struct BitWriter {
    pub(crate) bytes: Vec<u8>,
    acc: u64,
    /// Bits held in `acc`, always below 8 between calls.
    pending: u32,
}

impl BitWriter {
    /// The low `n` bits of `value`, `n <= 56`.
    pub(crate) fn write(&mut self, value: u64, n: u32) {
        if n == 0 {
            return;
        }
        self.acc = (self.acc << n) | (value & ((1 << n) - 1));
        self.pending += n;
        while self.pending >= 8 {
            self.pending -= 8;
            self.bytes.push((self.acc >> self.pending) as u8);
        }
    }

    pub(crate) fn write_signed(&mut self, value: i64, n: u32) {
        self.write(value as u64, n);
    }

    /// `zeros` 0 bits, then a 1 bit.
    pub(crate) fn write_unary(&mut self, mut zeros: u64) {
        while zeros >= 32 {
            self.write(0, 32);
            zeros -= 32;
        }
        self.write(1, zeros as u32 + 1);
    }

    /// Pads with 0 bits to a byte boundary.
    pub(crate) fn align(&mut self) {
        if self.pending > 0 {
            self.write(0, 8 - self.pending);
        }
    }
}

/// CRC-8, polynomial x^8 + x^2 + x + 1, initial 0: the frame header check.
pub(crate) fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |crc, &b| CRC8[usize::from(crc ^ b)])
}

/// CRC-16, polynomial x^16 + x^15 + x^2 + 1, initial 0: the whole-frame check.
pub(crate) fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |crc, &b| {
        (crc << 8) ^ CRC16[usize::from((crc >> 8) as u8 ^ b)]
    })
}

const CRC8: [u8; 256] = {
    let mut table = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u8;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

const CRC16: [u16; 256] = {
    let mut table = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = (i as u16) << 8;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crcs_match_the_catalogue_check_values() {
        // CRC-8/SMBUS and CRC-16/UMTS (the FLAC CRCs) of "123456789".
        assert_eq!(crc8(b"123456789"), 0xF4);
        assert_eq!(crc16(b"123456789"), 0xFEE8);
    }

    #[test]
    fn writer_and_reader_agree() {
        let mut w = BitWriter::default();
        w.write(0b101, 3);
        w.write_signed(-5, 7);
        w.write_unary(40);
        w.write(0xFFFF_FFFF, 32);
        w.write_signed(-1, 1);
        w.align();
        let mut r = BitReader::new(&w.bytes);
        assert_eq!(r.read(3).unwrap(), 0b101);
        assert_eq!(r.read_signed(7).unwrap(), -5);
        assert_eq!(r.read_unary(40, "long").unwrap(), 40);
        assert_eq!(r.read(32).unwrap(), 0xFFFF_FFFF);
        assert_eq!(r.read_signed(1).unwrap(), -1);
        assert_eq!(r.read_signed(0).unwrap(), 0);
        r.align();
        assert!(r.at_end());
        assert!(matches!(
            r.read(1),
            Err(Error::Corrupt("flac: truncated data"))
        ));
    }

    #[test]
    fn unary_stops_at_its_maximum() {
        let zeros = [0u8; 8];
        assert!(matches!(
            BitReader::new(&zeros).read_unary(20, "long"),
            Err(Error::Corrupt("long"))
        ));
        assert!(matches!(
            BitReader::new(&zeros).read_unary(100, "long"),
            Err(Error::Corrupt("flac: truncated data"))
        ));
    }
}
