//! Canonical Huffman decode and encode tables, plus the Annex K table
//! definitions used by the encoder.
//!
//! Table construction rejects a code space that assigns the all-ones code or
//! is over-subscribed (`code >= 1 << length`), matching T.81 C.2 and libjpeg.

use primateria_core::{Error, Result};

use crate::bitreader::BitReader;

/// Codes up to this many bits are found with one table lookup.
const LOOKAHEAD: u32 = 9;

/// A canonical Huffman table used while decoding.
#[derive(Debug)]
pub(crate) struct DecodeTable {
    maxcode: [i32; 17],
    mincode: [i32; 17],
    valptr: [i32; 17],
    symbols: Vec<u8>,
    /// By the next `LOOKAHEAD` bits: `symbol << 8 | length`, or 0 when the
    /// code is longer.
    fast: Vec<u16>,
}

impl DecodeTable {
    /// Builds a table from the 16 DHT counts and its symbol list.
    ///
    /// `Corrupt("jpeg: invalid table")` when the counts do not match the
    /// symbol count, the symbol list is empty, or the code is over-subscribed
    /// / assigns the all-ones code.
    pub(crate) fn from_dht(counts: &[u8; 16], symbols: Vec<u8>) -> Result<Self> {
        let mut huffsize = Vec::new();
        for (index, &count) in counts.iter().enumerate() {
            for _ in 0..count {
                huffsize.push((index + 1) as u8);
            }
        }
        if huffsize.is_empty() || huffsize.len() != symbols.len() {
            return Err(Error::Corrupt("jpeg: invalid table"));
        }

        let mut huffcode = vec![0u32; huffsize.len()];
        let mut code = 0u32;
        let mut si = u32::from(huffsize[0]);
        let mut p = 0usize;
        loop {
            while p < huffsize.len() && u32::from(huffsize[p]) == si {
                huffcode[p] = code;
                code += 1;
                p += 1;
            }
            // Rejects both over-subscription and assignment of the all-ones code.
            if code >= (1u32 << si) {
                return Err(Error::Corrupt("jpeg: invalid table"));
            }
            if p >= huffsize.len() {
                break;
            }
            code <<= 1;
            si += 1;
            if si > 16 {
                return Err(Error::Corrupt("jpeg: invalid table"));
            }
        }

        let mut maxcode = [-1i32; 17];
        let mut mincode = [0i32; 17];
        let mut valptr = [0i32; 17];
        let mut p = 0usize;
        for length in 1..=16usize {
            let count = usize::from(counts[length - 1]);
            if count > 0 {
                valptr[length] = p as i32;
                mincode[length] = huffcode[p] as i32;
                p += count;
                maxcode[length] = huffcode[p - 1] as i32;
            }
        }

        let mut fast = vec![0u16; 1 << LOOKAHEAD];
        for length in 1..=LOOKAHEAD as usize {
            if maxcode[length] < 0 {
                continue;
            }
            for code in mincode[length]..=maxcode[length] {
                let symbol = symbols[(valptr[length] + code - mincode[length]) as usize];
                let shift = LOOKAHEAD as usize - length;
                let first = (code as usize) << shift;
                fast[first..first + (1 << shift)].fill(u16::from(symbol) << 8 | length as u16);
            }
        }

        Ok(DecodeTable {
            maxcode,
            mincode,
            valptr,
            symbols,
            fast,
        })
    }

    /// Reads one Huffman-coded symbol.
    ///
    /// `Corrupt("jpeg: truncated data")` from the bit reader, or
    /// `Corrupt("jpeg: invalid Huffman code")` when no code matches within 16 bits.
    pub(crate) fn decode(&self, br: &mut BitReader<'_>) -> Result<u8> {
        let bits = br.peek(16);
        let entry = self.fast[(bits >> (16 - LOOKAHEAD)) as usize];
        if entry != 0 {
            br.consume(u32::from(entry & 0xFF))?;
            return Ok((entry >> 8) as u8);
        }
        for length in LOOKAHEAD as usize + 1..=16 {
            let code = (bits >> (16 - length)) as i32;
            if code <= self.maxcode[length] {
                // Too few bits before a marker or the end is that error.
                br.consume(length as u32)?;
                let index = self.valptr[length] + (code - self.mincode[length]);
                return self
                    .symbols
                    .get(index as usize)
                    .copied()
                    .ok_or(Error::Corrupt("jpeg: invalid Huffman code"));
            }
        }
        br.consume(16)?;
        Err(Error::Corrupt("jpeg: invalid Huffman code"))
    }
}

/// A canonical Huffman table used while encoding.
pub(crate) struct EncodeTable {
    codes: [u16; 256],
    lengths: [u8; 256],
}

impl EncodeTable {
    /// Builds an encode table from known-valid counts and symbols (Annex K).
    pub(crate) fn from_spec(counts: &[u8; 16], symbols: &[u8]) -> Self {
        let mut huffsize = Vec::new();
        for (index, &count) in counts.iter().enumerate() {
            for _ in 0..count {
                huffsize.push((index + 1) as u8);
            }
        }
        debug_assert_eq!(huffsize.len(), symbols.len());

        let mut huffcode = vec![0u32; huffsize.len()];
        let mut code = 0u32;
        let mut si = huffsize.first().map_or(1, |&s| u32::from(s));
        let mut p = 0usize;
        loop {
            while p < huffsize.len() && u32::from(huffsize[p]) == si {
                huffcode[p] = code;
                code += 1;
                p += 1;
            }
            if p >= huffsize.len() {
                break;
            }
            code <<= 1;
            si += 1;
        }

        let mut table = EncodeTable {
            codes: [0u16; 256],
            lengths: [0u8; 256],
        };
        for (index, &symbol) in symbols.iter().enumerate() {
            table.codes[symbol as usize] = huffcode[index] as u16;
            table.lengths[symbol as usize] = huffsize[index];
        }
        table
    }

    /// `(code, bit length)` for `symbol`; the length is 0 for absent symbols.
    pub(crate) fn code(&self, symbol: u8) -> (u16, u8) {
        (self.codes[symbol as usize], self.lengths[symbol as usize])
    }
}

/// Extends a `size`-bit magnitude to a signed JPEG coefficient (T.81 F.12).
pub(crate) fn receive_extend(value: u32, size: u32) -> i32 {
    if size == 0 {
        0
    } else if value < (1u32 << (size - 1)) {
        value as i32 - (1i32 << size) + 1
    } else {
        value as i32
    }
}

/// Annex K.3 DC luminance code lengths.
pub(crate) const DC_LUMA_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
/// Annex K.3 DC luminance symbols.
pub(crate) const DC_LUMA_VALS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
/// Annex K.4 DC chrominance code lengths.
pub(crate) const DC_CHROMA_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
/// Annex K.4 DC chrominance symbols.
pub(crate) const DC_CHROMA_VALS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
/// Annex K.5 AC luminance code lengths.
pub(crate) const AC_LUMA_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7D];
/// Annex K.5 AC luminance symbols.
pub(crate) const AC_LUMA_VALS: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
    0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0,
    0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28,
    0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
    0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
    0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
    0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
    0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5,
    0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
    0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa,
];
/// Annex K.6 AC chrominance code lengths.
pub(crate) const AC_CHROMA_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
/// Annex K.6 AC chrominance symbols.
pub(crate) const AC_CHROMA_VALS: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71,
    0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0,
    0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26,
    0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
    0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
    0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
    0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
    0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3,
    0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda,
    0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa,
];

#[cfg(test)]
mod tests {
    use super::*;

    fn bits_for(code: u16, length: u8) -> Vec<u8> {
        // Pack the code MSB-first, stuffing 0xFF bytes and padding with 1 bits,
        // exactly like the entropy coder does.
        let mut bytes = Vec::new();
        let mut accumulator = 0u8;
        let mut count = 0u8;
        for i in 0..length as usize {
            let bit = ((code >> (length as usize - 1 - i)) & 1) as u8;
            accumulator = (accumulator << 1) | bit;
            count += 1;
            if count == 8 {
                bytes.push(accumulator);
                if accumulator == 0xFF {
                    bytes.push(0x00);
                }
                accumulator = 0;
                count = 0;
            }
        }
        if count > 0 {
            let padding = 8 - count;
            accumulator = (accumulator << padding) | ((1u8 << padding) - 1);
            bytes.push(accumulator);
            if accumulator == 0xFF {
                bytes.push(0x00);
            }
        }
        bytes
    }

    #[test]
    fn decodes_canonical_codes() {
        let table = DecodeTable::from_dht(&DC_LUMA_BITS, DC_LUMA_VALS.to_vec()).unwrap();
        let encoder = EncodeTable::from_spec(&DC_LUMA_BITS, &DC_LUMA_VALS);
        for symbol in 0..12u8 {
            let (code, length) = encoder.code(symbol);
            assert!(length > 0);
            let bytes = bits_for(code, length);
            let mut br = BitReader::new(&bytes, 0);
            match table.decode(&mut br) {
                Ok(decoded) => assert_eq!(
                    decoded, symbol,
                    "symbol {symbol} code {code:b} len {length}"
                ),
                Err(err) => panic!("symbol {symbol} code {code:b} len {length}: {err:?}"),
            }
        }
    }

    #[test]
    fn rejects_over_subscribed_table() {
        let mut counts = [0u8; 16];
        counts[0] = 3;
        let err = DecodeTable::from_dht(&counts, vec![1, 2, 3]).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: invalid table")));
    }

    #[test]
    fn rejects_all_ones_code() {
        let mut counts = [0u8; 16];
        counts[0] = 2;
        let err = DecodeTable::from_dht(&counts, vec![1, 2]).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: invalid table")));
    }

    #[test]
    fn rejects_empty_table() {
        let counts = [0u8; 16];
        let err = DecodeTable::from_dht(&counts, Vec::new()).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: invalid table")));
    }

    #[test]
    fn rejects_count_symbol_mismatch() {
        let mut counts = [0u8; 16];
        counts[0] = 1;
        let err = DecodeTable::from_dht(&counts, vec![1, 2]).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: invalid table")));
    }

    #[test]
    fn extends_signed_magnitudes() {
        assert_eq!(receive_extend(0, 1), -1);
        assert_eq!(receive_extend(1, 1), 1);
        assert_eq!(receive_extend(0, 2), -3);
        assert_eq!(receive_extend(1, 2), -2);
        assert_eq!(receive_extend(2, 2), 2);
        assert_eq!(receive_extend(3, 2), 3);
        assert_eq!(receive_extend(0, 0), 0);
    }

    #[test]
    fn annex_k_dc_tables_have_twelve_symbols() {
        assert_eq!(DC_LUMA_VALS.len(), 12);
        assert_eq!(DC_CHROMA_VALS.len(), 12);
        assert_eq!(AC_LUMA_VALS.len(), 162);
        assert_eq!(AC_CHROMA_VALS.len(), 162);
    }

    #[test]
    fn invalid_huffman_code_is_an_error() {
        let table = DecodeTable::from_dht(&DC_LUMA_BITS, DC_LUMA_VALS.to_vec()).unwrap();
        // Sixteen 1-bits (stuffed so the reader sees data, not markers).
        let bytes = [0xFF, 0x00, 0xFF, 0x00];
        let mut br = BitReader::new(&bytes, 0);
        let err = table.decode(&mut br).unwrap_err();
        assert!(matches!(err, Error::Corrupt("jpeg: invalid Huffman code")));
    }
}
