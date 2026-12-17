use primateria_core::{Error, Result};

use crate::bitreader::BitReader;

pub(crate) const MAX_CODE_LENGTH: u8 = 15;

/// Order in which the 19 code-length-code lengths appear in the bitstream.
pub(crate) const CODE_LENGTH_ORDER: [usize; 19] = [
    17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
];

#[derive(Debug, Clone)]
pub(crate) struct HuffmanCode {
    counts: [u16; 16],
    symbols: Vec<u16>,
    single: Option<u16>,
    max_length: u8,
}

impl HuffmanCode {
    /// Validates and builds. Exactly one non-zero length ⇒ `single`, no bits per symbol.
    pub(crate) fn from_lengths(lengths: &[u8]) -> Result<Self> {
        let mut counts = [0u16; 16];
        let mut used = 0usize;
        let mut last_symbol = 0u16;
        let mut max_length = 0u8;

        for (symbol, &length) in lengths.iter().enumerate() {
            if length > MAX_CODE_LENGTH {
                return Err(Error::Corrupt("webp: code length exceeds 15"));
            }
            if length != 0 {
                let Some(slot) = counts.get_mut(length as usize) else {
                    return Err(Error::Corrupt("webp: code length exceeds 15"));
                };
                *slot += 1;
                used += 1;
                last_symbol = symbol as u16;
                if length > max_length {
                    max_length = length;
                }
            }
        }

        if used == 0 {
            return Err(Error::Corrupt("webp: empty huffman code"));
        }

        if used == 1 {
            return Ok(HuffmanCode {
                counts,
                symbols: vec![last_symbol],
                single: Some(last_symbol),
                max_length,
            });
        }

        // Kraft equality: a complete canonical code exactly fills the code space.
        let mut kraft = 0u64;
        for (length, &count) in counts.iter().enumerate().skip(1).take(max_length as usize) {
            kraft += u64::from(count) << (max_length as usize - length);
        }
        if kraft != 1u64 << max_length {
            return Err(Error::Corrupt("webp: incomplete huffman code"));
        }

        let mut symbols = Vec::with_capacity(used);
        for length in 1..=max_length {
            for (symbol, &value) in lengths.iter().enumerate() {
                if value == length {
                    symbols.push(symbol as u16);
                }
            }
        }

        Ok(HuffmanCode {
            counts,
            symbols,
            single: None,
            max_length,
        })
    }

    pub(crate) fn read_symbol(&self, br: &mut BitReader<'_>) -> Result<u16> {
        if let Some(symbol) = self.single {
            return Ok(symbol);
        }

        let mut code = 0u32;
        let mut first = 0u32;
        let mut index = 0usize;
        for length in 1..=self.max_length {
            code = (code << 1) | br.read_bits(1)?;
            let count = u32::from(self.counts[length as usize]);
            if code >= first && code - first < count {
                let position = index + (code - first) as usize;
                return self
                    .symbols
                    .get(position)
                    .copied()
                    .ok_or(Error::Corrupt("webp: invalid huffman code"));
            }
            index += count as usize;
            first = (first + count) << 1;
        }
        Err(Error::Corrupt("webp: invalid huffman code"))
    }
}

/// Reads one prefix code (simple or normal form) for an alphabet of `alphabet_size`
/// symbols.
pub(crate) fn read_huffman_code(
    br: &mut BitReader<'_>,
    alphabet_size: usize,
) -> Result<HuffmanCode> {
    if br.read_bits(1)? == 1 {
        // Simple code: one or two symbols, each with code length 1.
        let num_symbols = br.read_bits(1)? + 1;
        let first_is_8_bits = br.read_bits(1)? == 1;
        let sym0 = br.read_bits(if first_is_8_bits { 8 } else { 1 })?;
        if sym0 as usize >= alphabet_size {
            return Err(Error::Corrupt("webp: huffman symbol out of range"));
        }
        let mut lengths = vec![0u8; alphabet_size];
        lengths[sym0 as usize] = 1;
        if num_symbols == 2 {
            let sym1 = br.read_bits(8)?;
            if sym1 as usize >= alphabet_size {
                return Err(Error::Corrupt("webp: huffman symbol out of range"));
            }
            // Spec §6.2.1: duplicate symbols are allowed (inefficient but legal).
            // `from_lengths` collapses the equal-length pair into a single-symbol code.
            lengths[sym1 as usize] = 1;
        }
        return HuffmanCode::from_lengths(&lengths);
    }

    // Normal code: the code lengths themselves are prefix-coded.
    let num_code_lengths = br.read_bits(4)? as usize + 4;
    let mut code_length_lengths = [0u8; 19];
    for &symbol in CODE_LENGTH_ORDER.iter().take(num_code_lengths) {
        code_length_lengths[symbol] = br.read_bits(3)? as u8;
    }
    let code_length_code = HuffmanCode::from_lengths(&code_length_lengths)?;

    // `max_symbol` bounds how many code-length tokens follow, not how many
    // symbols they cover: a repeat token (16, 17, 18) fills several symbols
    // and counts once, as in libwebp. Symbols left unread get length 0.
    let max_symbol = if br.read_bits(1)? == 0 {
        alphabet_size
    } else {
        let length_nbits = 2 + 2 * br.read_bits(3)?;
        br.read_bits(length_nbits)? as usize + 2
    };
    if max_symbol > alphabet_size {
        return Err(Error::Corrupt("webp: huffman alphabet too large"));
    }

    let mut lengths = vec![0u8; alphabet_size];
    let mut symbol = 0usize;
    let mut previous = 8u8;
    let mut tokens_left = max_symbol;
    while symbol < alphabet_size && tokens_left > 0 {
        tokens_left -= 1;
        let code = code_length_code.read_symbol(br)?;
        if code < 16 {
            let length = code as u8;
            if let Some(slot) = lengths.get_mut(symbol) {
                *slot = length;
            }
            if length != 0 {
                previous = length;
            }
            symbol += 1;
        } else {
            let (extra_bits, base) = match code {
                16 => (2u32, 3usize),
                17 => (3, 3),
                _ => (7, 11),
            };
            let repeat = base + br.read_bits(extra_bits)? as usize;
            let value = if code == 16 { previous } else { 0 };
            let end = symbol.saturating_add(repeat);
            if end > alphabet_size {
                return Err(Error::Corrupt("webp: code length run overflows alphabet"));
            }
            if let Some(run) = lengths.get_mut(symbol..end) {
                run.fill(value);
            }
            symbol = end;
        }
    }

    HuffmanCode::from_lengths(&lengths)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct BitWriter {
        bytes: Vec<u8>,
        bit_count: usize,
    }

    impl BitWriter {
        fn new() -> Self {
            BitWriter {
                bytes: Vec::new(),
                bit_count: 0,
            }
        }

        fn push(&mut self, value: u32, count: u32) {
            for i in 0..count {
                if self.bit_count.is_multiple_of(8) {
                    self.bytes.push(0);
                }
                let bit = ((value >> i) & 1) as u8;
                if let Some(byte) = self.bytes.last_mut() {
                    *byte |= bit << (self.bit_count % 8);
                }
                self.bit_count += 1;
            }
        }
    }

    fn decode_one(code: &HuffmanCode, bytes: &[u8]) -> Result<u16> {
        let mut br = BitReader::new(bytes);
        code.read_symbol(&mut br)
    }

    #[test]
    fn decodes_two_bit_canonical_code() {
        let code = HuffmanCode::from_lengths(&[1, 2, 2]).unwrap();
        assert_eq!(decode_one(&code, &[0x01]).unwrap(), 1);
        assert_eq!(decode_one(&code, &[0x03]).unwrap(), 2);
        assert_eq!(decode_one(&code, &[0x00]).unwrap(), 0);
    }

    #[test]
    fn single_symbol_code_consumes_no_bits() {
        let code = HuffmanCode::from_lengths(&[1, 0, 0]).unwrap();
        let mut br = BitReader::new(&[0xFF]);
        assert_eq!(code.read_symbol(&mut br).unwrap(), 0);
        assert_eq!(br.bit_position(), 0);
        assert_eq!(br.read_bits(1).unwrap(), 1);
    }

    #[test]
    fn incomplete_code_is_rejected() {
        for lengths in [&[1u8, 1, 1][..], &[2u8, 2][..]] {
            let err = HuffmanCode::from_lengths(lengths).unwrap_err();
            assert!(matches!(
                err,
                Error::Corrupt("webp: incomplete huffman code")
            ));
        }
    }

    #[test]
    fn empty_code_is_rejected() {
        let err = HuffmanCode::from_lengths(&[0, 0, 0]).unwrap_err();
        assert!(matches!(err, Error::Corrupt("webp: empty huffman code")));
    }

    #[test]
    fn code_length_above_15_is_rejected() {
        let err = HuffmanCode::from_lengths(&[16]).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("webp: code length exceeds 15")
        ));
    }

    #[test]
    fn simple_code_reads_two_symbols() {
        // bit0 = 1 (simple), bit1 = 1 (two symbols), bit2 = 0 (1-bit first symbol),
        // bit3 = 0 ⇒ symbol 0, bits 4..11 = 1,0,0,0,0,0,0,0 ⇒ symbol 1,
        // bit12 = 0 ⇒ symbol 0, bit13 = 1 ⇒ symbol 1.
        let mut br = BitReader::new(&[0x13, 0x20]);
        let code = read_huffman_code(&mut br, 256).unwrap();
        assert_eq!(code.read_symbol(&mut br).unwrap(), 0);
        assert_eq!(code.read_symbol(&mut br).unwrap(), 1);
    }

    #[test]
    fn simple_code_accepts_duplicate_symbols() {
        // Spec §6.2.1: "Duplicate symbols are allowed, but inefficient"; libwebp
        // accepts them, so the pair collapses to a single-symbol code.
        let mut br = BitReader::new(&[0x03, 0x00]);
        let code = read_huffman_code(&mut br, 256).unwrap();
        let before = br.bit_position();
        assert_eq!(code.read_symbol(&mut br).unwrap(), 0);
        assert_eq!(
            br.bit_position(),
            before,
            "a collapsed single-symbol code consumes no bits"
        );
    }

    #[test]
    fn simple_code_rejects_symbol_out_of_alphabet() {
        let mut br = BitReader::new(&[0x13, 0x20]);
        let err = read_huffman_code(&mut br, 1).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("webp: huffman symbol out of range")
        ));
    }

    #[test]
    fn normal_code_reads_lengths_from_code_length_code() {
        let mut w = BitWriter::new();
        w.push(0, 1); // not a simple code
        w.push(15, 4); // num_code_lengths = 19
        for &symbol in CODE_LENGTH_ORDER.iter() {
            // symbols 0 and 1 get code length 1, everything else 0
            w.push(u32::from(u8::from(symbol == 0 || symbol == 1)), 3);
        }
        w.push(0, 1); // max_symbol = alphabet_size (4)
        w.push(1, 1); // symbol 0 → code length 1
        w.push(1, 1); // symbol 1 → code length 1
        w.push(0, 1); // symbol 2 → code length 0
        w.push(0, 1); // symbol 3 → code length 0
        w.push(0, 1); // first payload bit: symbol 0

        let mut br = BitReader::new(&w.bytes);
        let code = read_huffman_code(&mut br, 4).unwrap();
        assert_eq!(code.read_symbol(&mut br).unwrap(), 0);
    }

    #[test]
    fn max_symbol_counts_length_tokens_not_symbols() {
        // libwebp's reading: max_symbol bounds how many code-length tokens are
        // read, and one repeat token covers several symbols.
        let mut w = BitWriter::new();
        w.push(0, 1); // not a simple code
        w.push(0, 4); // num_code_lengths = 4: symbols 17, 18, 0, 1
        for length in [1, 0, 0, 1] {
            w.push(length, 3); // 17 and 1 get code length 1: 1 → bit 0, 17 → bit 1
        }
        w.push(1, 1); // max_symbol is given
        w.push(0, 3); // length_nbits = 2
        w.push(1, 2); // max_symbol = 2 + 1 = 3 tokens
        w.push(0, 1); // token 1: symbol 0 → code length 1
        w.push(0, 1); // token 2: symbol 1 → code length 1
        w.push(1, 1); // token 3: 17, a run of zeros…
        w.push(7, 3); // …of 3 + 7 = 10, covering symbols 2 to 11
        w.push(1, 1); // first payload bit: symbol 1

        let mut br = BitReader::new(&w.bytes);
        let code = read_huffman_code(&mut br, 40).unwrap();
        assert_eq!(code.read_symbol(&mut br).unwrap(), 1);
    }

    #[test]
    fn a_run_past_the_alphabet_is_rejected() {
        let mut w = BitWriter::new();
        w.push(0, 1); // not a simple code
        w.push(0, 4); // num_code_lengths = 4: symbols 17, 18, 0, 1
        for length in [1, 0, 0, 1] {
            w.push(length, 3);
        }
        w.push(0, 1); // max_symbol = alphabet_size
        w.push(0, 1); // symbol 0 → code length 1
        w.push(1, 1); // 17: a run of zeros…
        w.push(7, 3); // …of 10, but only 4 symbols remain

        let mut br = BitReader::new(&w.bytes);
        let err = read_huffman_code(&mut br, 5).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("webp: code length run overflows alphabet")
        ));
    }
}
