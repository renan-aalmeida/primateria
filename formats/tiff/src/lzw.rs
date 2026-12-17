//! TIFF new-style LZW: MSB-first codes with the early-change width rule.

use primateria_core::{Error, Result};

const CLEAR: u16 = 256;
const EOI: u16 = 257;
const FIRST_ASSIGNED: u16 = 258;
const MAX_CODE: usize = 4096;

struct BitReader<'a> {
    input: &'a [u8],
    bit: usize,
}

impl BitReader<'_> {
    fn read(&mut self, width: u8) -> Option<u16> {
        let width = usize::from(width);
        if self.bit.checked_add(width)? > self.input.len().checked_mul(8)? {
            return None;
        }
        let mut value = 0u16;
        for _ in 0..width {
            let byte = *self.input.get(self.bit / 8)?;
            let bit = (byte >> (7 - self.bit % 8)) & 1;
            value = (value << 1) | u16::from(bit);
            self.bit += 1;
        }
        Some(value)
    }
}

/// Expands the string for `code` into `stack`, most-significant byte last; the
/// caller emits it in reverse. Returns `false` on a cycle or a full stack.
fn expand(
    mut code: u16,
    prefix: &[u16; MAX_CODE],
    suffix: &[u8; MAX_CODE],
    stack: &mut [u8; MAX_CODE],
    sp: &mut usize,
) -> bool {
    loop {
        if *sp >= MAX_CODE {
            return false;
        }
        if code < 256 {
            stack[*sp] = code as u8;
            *sp += 1;
            return true;
        }
        let slot = usize::from(code);
        if slot >= MAX_CODE {
            return false;
        }
        stack[*sp] = suffix[slot];
        *sp += 1;
        let next = prefix[slot];
        if next >= code {
            return false;
        }
        code = next;
    }
}

/// `UnsupportedFeature("tiff: old-style LZW")`, `Corrupt("tiff: lzw code")`;
/// EOF, a dangling partial code and a missing EOI all end the strip cleanly.
pub(crate) fn decode(input: &[u8], expected: usize) -> Result<Vec<u8>> {
    let mut reader = BitReader { input, bit: 0 };
    let Some(first) = reader.read(9) else {
        return Ok(Vec::new());
    };
    if first != CLEAR {
        return Err(Error::UnsupportedFeature("tiff: old-style LZW"));
    }

    let mut prefix = [0u16; MAX_CODE];
    let mut suffix = [0u8; MAX_CODE];
    let mut first_byte = [0u8; MAX_CODE];
    for value in 0..256 {
        suffix[value] = value as u8;
        first_byte[value] = value as u8;
    }

    let mut next_code = FIRST_ASSIGNED;
    let mut width = 9u8;
    let mut prev: Option<u16> = None;
    let mut out = Vec::new();
    let mut stack = [0u8; MAX_CODE];

    while let Some(code) = reader.read(width) {
        if code == CLEAR {
            next_code = FIRST_ASSIGNED;
            width = 9;
            prev = None;
            continue;
        }
        if code == EOI {
            break;
        }

        let mut sp = 0usize;
        let first_of_string = if code == next_code {
            let Some(previous) = prev else {
                return Err(Error::Corrupt("tiff: lzw code"));
            };
            // The stack is emitted in reverse, so the appended byte, which
            // comes last in the output, goes on first.
            let appended = first_byte[previous as usize];
            stack[0] = appended;
            sp = 1;
            if !expand(previous, &prefix, &suffix, &mut stack, &mut sp) {
                return Err(Error::Corrupt("tiff: lzw code"));
            }
            appended
        } else {
            if code > next_code {
                return Err(Error::Corrupt("tiff: lzw code"));
            }
            if !expand(code, &prefix, &suffix, &mut stack, &mut sp) {
                return Err(Error::Corrupt("tiff: lzw code"));
            }
            first_byte[code as usize]
        };

        for index in (0..sp).rev() {
            if out.len() >= expected {
                break;
            }
            out.push(stack[index]);
        }

        if let Some(previous) = prev {
            let index = next_code as usize;
            if index < MAX_CODE {
                prefix[index] = previous;
                suffix[index] = first_of_string;
                first_byte[index] = first_byte[previous as usize];
                next_code += 1;
                if next_code == (1 << width) - 1 && width < 12 {
                    width += 1;
                }
            }
        }
        prev = Some(code);
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct BitWriter {
        out: Vec<u8>,
        current: u8,
        bits: u8,
    }

    impl BitWriter {
        fn new() -> Self {
            BitWriter {
                out: Vec::new(),
                current: 0,
                bits: 0,
            }
        }

        fn write(&mut self, value: u16, width: u8) {
            for shift in (0..width).rev() {
                let bit = ((value >> shift) & 1) as u8;
                self.current = (self.current << 1) | bit;
                self.bits += 1;
                if self.bits == 8 {
                    self.out.push(self.current);
                    self.current = 0;
                    self.bits = 0;
                }
            }
        }

        fn finish(mut self) -> Vec<u8> {
            if self.bits > 0 {
                self.current <<= 8 - self.bits;
                self.out.push(self.current);
            }
            self.out
        }
    }

    fn literal_stream(bytes: &[u8]) -> Vec<u8> {
        let mut writer = BitWriter::new();
        writer.write(CLEAR, 9);
        for &byte in bytes {
            writer.write(u16::from(byte), 9);
        }
        writer.write(EOI, 9);
        writer.finish()
    }

    #[test]
    fn decodes_literal_stream() {
        let stream = literal_stream(b"abc");
        assert_eq!(decode(&stream, 3).expect("decode"), b"abc");
    }

    #[test]
    fn decodes_overlapping_code() {
        let mut writer = BitWriter::new();
        writer.write(CLEAR, 9);
        writer.write(0x61, 9);
        writer.write(0x62, 9);
        writer.write(258, 9);
        writer.write(EOI, 9);
        let stream = writer.finish();
        assert_eq!(decode(&stream, 4).expect("decode"), b"abab");
    }

    #[test]
    fn decodes_code_equal_to_next_code_in_order() {
        // "ABABABA": the last code is the one being defined (KwKwK), so its
        // string is "AB" followed by the first byte of "AB".
        let mut writer = BitWriter::new();
        writer.write(CLEAR, 9);
        writer.write(u16::from(b'A'), 9);
        writer.write(u16::from(b'B'), 9);
        writer.write(258, 9);
        writer.write(260, 9);
        writer.write(EOI, 9);
        let stream = writer.finish();
        assert_eq!(decode(&stream, 7).expect("decode"), b"ABABABA");
    }

    #[test]
    fn decodes_300_literal_stream() {
        let input: Vec<u8> = (0..300).map(|value| (value % 251) as u8).collect();
        let stream = crate::fixture_gen::lzw_literal_encode(&input);
        assert_eq!(decode(&stream, input.len()).expect("decode"), input);
    }

    #[test]
    fn widens_code_after_510_entries() {
        let mut writer = BitWriter::new();
        writer.write(CLEAR, 9);
        for value in 0..254u16 {
            writer.write(value % 251, 9);
        }
        // After 254 literals `next_code == 511`, so this code and the EOI are
        // ten bits wide.
        writer.write(200, 10);
        writer.write(EOI, 10);
        let stream = writer.finish();
        assert_eq!(decode(&stream, 255).expect("decode").len(), 255);
    }

    #[test]
    fn widens_code_after_1023_and_2047_entries() {
        let mut writer = BitWriter::new();
        writer.write(CLEAR, 9);
        let mut expected = Vec::new();
        for value in 0..254u16 {
            let byte = (value % 251) as u8;
            writer.write(u16::from(byte), 9);
            expected.push(byte);
        }
        for value in 0..512u16 {
            let byte = ((value + 7) % 251) as u8;
            writer.write(u16::from(byte), 10);
            expected.push(byte);
        }
        for value in 0..1024u16 {
            let byte = ((value + 13) % 251) as u8;
            writer.write(u16::from(byte), 11);
            expected.push(byte);
        }
        // After 254 + 512 + 1024 literals `next_code` is 2047, so this code and
        // the EOI are twelve bits wide.
        writer.write(77, 12);
        expected.push(77);
        writer.write(EOI, 12);
        let stream = writer.finish();
        assert_eq!(decode(&stream, expected.len()).expect("decode"), expected);
    }

    #[test]
    fn rejects_old_style_first_code() {
        let mut writer = BitWriter::new();
        writer.write(65, 9);
        let stream = writer.finish();
        assert!(matches!(
            decode(&stream, 10),
            Err(Error::UnsupportedFeature("tiff: old-style LZW"))
        ));
    }

    #[test]
    fn rejects_code_above_next() {
        let mut writer = BitWriter::new();
        writer.write(CLEAR, 9);
        writer.write(300, 9);
        let stream = writer.finish();
        assert!(matches!(
            decode(&stream, 10),
            Err(Error::Corrupt("tiff: lzw code"))
        ));
    }

    #[test]
    fn stops_at_expected_length() {
        let stream = literal_stream(b"abcdefghij");
        assert_eq!(decode(&stream, 5).expect("decode"), b"abcde");
    }

    #[test]
    fn tolerates_missing_eoi() {
        let mut writer = BitWriter::new();
        writer.write(CLEAR, 9);
        for &byte in b"abc" {
            writer.write(u16::from(byte), 9);
        }
        let stream = writer.finish();
        assert_eq!(decode(&stream, 3).expect("decode"), b"abc");
    }

    #[test]
    fn tolerates_truncated_final_code() {
        assert_eq!(decode(&[0x80, 0x00], 10).expect("decode"), Vec::<u8>::new());
    }
}
