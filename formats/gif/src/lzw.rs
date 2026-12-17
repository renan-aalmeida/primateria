//! LSB-first bit reader/writer and GIF LZW decode/encode.

use std::collections::HashMap;

use primateria_core::{Error, Result};

const MAX_CODES: usize = 4096;

#[derive(Clone, Copy)]
struct Entry {
    prefix: u16,
    suffix: u8,
    first: u8,
}

struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        BitReader { data, bit_pos: 0 }
    }

    fn read(&mut self, width: u8) -> Option<u32> {
        let width = usize::from(width);
        let end = self.bit_pos.checked_add(width)?;
        if end > self.data.len().checked_mul(8)? {
            return None;
        }
        let mut value = 0u32;
        for offset in 0..width {
            let pos = self.bit_pos + offset;
            let bit = (self.data[pos / 8] >> (pos % 8)) & 1;
            value |= u32::from(bit) << offset;
        }
        self.bit_pos = end;
        Some(value)
    }
}

struct BitWriter {
    bytes: Vec<u8>,
    acc: u64,
    bits: u8,
}

impl BitWriter {
    fn new() -> Self {
        BitWriter {
            bytes: Vec::new(),
            acc: 0,
            bits: 0,
        }
    }

    fn write(&mut self, code: u32, width: u8) {
        self.acc |= u64::from(code) << self.bits;
        self.bits += width;
        while self.bits >= 8 {
            self.bytes.push(self.acc as u8);
            self.acc >>= 8;
            self.bits -= 8;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.bytes.push(self.acc as u8);
        }
        self.bytes
    }
}

/// Decodes an LZW payload to exactly `pixel_count` palette indices.
///
/// The decoder stays one dictionary entry behind the encoder, so it widens at
/// `next == 1 << width` while the encoder widens at `next == (1 << width) + 1`.
pub(crate) fn decode(min_code_size: u8, data: &[u8], pixel_count: usize) -> Result<Vec<u8>> {
    if !(2..=8).contains(&min_code_size) {
        return Err(Error::Corrupt("gif: invalid LZW code size"));
    }
    let clear = 1u16 << min_code_size;
    let eoi = clear + 1;

    let mut dictionary = vec![
        Entry {
            prefix: 0,
            suffix: 0,
            first: 0,
        };
        MAX_CODES
    ];
    for code in 0..clear {
        dictionary[usize::from(code)] = Entry {
            prefix: 0,
            suffix: code as u8,
            first: code as u8,
        };
    }

    let mut next = clear + 2;
    let mut width = min_code_size + 1;
    let mut previous: Option<u16> = None;
    let mut out: Vec<u8> = Vec::new();
    let mut scratch: Vec<u8> = Vec::with_capacity(MAX_CODES);
    let mut bit_reader = BitReader::new(data);
    let mut saw_eoi = false;

    while out.len() < pixel_count {
        let code = match bit_reader.read(width) {
            Some(code) => code as u16,
            None => return Err(Error::Corrupt("gif: truncated image data")),
        };

        if code == clear {
            next = clear + 2;
            width = min_code_size + 1;
            previous = None;
            continue;
        }
        if code == eoi {
            saw_eoi = true;
            break;
        }

        let insert = match previous {
            None => {
                if code >= clear {
                    return Err(Error::Corrupt("gif: invalid LZW code"));
                }
                scratch.clear();
                scratch.push(code as u8);
                None
            }
            Some(prev) => {
                if code < next {
                    expand(code, clear, next, &dictionary, &mut scratch)?;
                    Some((prev, scratch[0]))
                } else if code == next {
                    expand(prev, clear, next, &dictionary, &mut scratch)?;
                    let first = dictionary[usize::from(prev)].first;
                    scratch.push(first);
                    Some((prev, first))
                } else {
                    return Err(Error::Corrupt("gif: invalid LZW code"));
                }
            }
        };

        let remaining = pixel_count - out.len();
        let take = scratch.len().min(remaining);
        out.extend_from_slice(&scratch[..take]);

        if let Some((prefix, suffix)) = insert {
            if next < MAX_CODES as u16 {
                dictionary[usize::from(next)] = Entry {
                    prefix,
                    suffix,
                    first: dictionary[usize::from(prefix)].first,
                };
                next += 1;
                if next == (1u16 << width) && width < 12 {
                    width += 1;
                }
            }
        }

        previous = Some(code);
    }

    if saw_eoi && out.len() < pixel_count {
        return Err(Error::Corrupt("gif: truncated image data"));
    }
    Ok(out)
}

fn expand(
    code: u16,
    clear: u16,
    next: u16,
    dictionary: &[Entry],
    scratch: &mut Vec<u8>,
) -> Result<()> {
    scratch.clear();
    let mut current = code;
    loop {
        if current < clear {
            scratch.push(current as u8);
            break;
        }
        if current >= next {
            return Err(Error::Corrupt("gif: invalid LZW code"));
        }
        scratch.push(dictionary[usize::from(current)].suffix);
        current = dictionary[usize::from(current)].prefix;
    }
    scratch.reverse();
    Ok(())
}

pub(crate) fn encode(min_code_size: u8, indices: &[u8]) -> Vec<u8> {
    let min = min_code_size.clamp(2, 8);
    let clear = 1u16 << min;
    let eoi = clear + 1;
    let mut width = min + 1;
    let mut next = clear + 2;
    let mut dictionary: HashMap<(u16, u8), u16> = HashMap::new();
    let mut writer = BitWriter::new();
    writer.write(u32::from(clear), width);

    let Some((&first, rest)) = indices.split_first() else {
        writer.write(u32::from(eoi), width);
        return writer.finish();
    };

    let mut current = u16::from(first);
    for &byte in rest {
        if let Some(&code) = dictionary.get(&(current, byte)) {
            current = code;
            continue;
        }
        writer.write(u32::from(current), width);
        if next < MAX_CODES as u16 {
            dictionary.insert((current, byte), next);
            next += 1;
            if next == (1u16 << width) + 1 && width < 12 {
                width += 1;
            }
        } else {
            writer.write(u32::from(clear), width);
            dictionary.clear();
            next = clear + 2;
            width = min + 1;
        }
        current = u16::from(byte);
    }

    writer.write(u32::from(current), width);
    // The decoder adds one entry for this final code before reading EOI, so it
    // may widen the code size.
    if next == (1u16 << width) && width < 12 {
        width += 1;
    }
    writer.write(u32::from(eoi), width);
    writer.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw_codes(codes: &[(u32, u8)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut acc = 0u64;
        let mut bits = 0u8;
        for &(code, width) in codes {
            acc |= u64::from(code) << bits;
            bits += width;
            while bits >= 8 {
                bytes.push(acc as u8);
                acc >>= 8;
                bits -= 8;
            }
        }
        if bits > 0 {
            bytes.push(acc as u8);
        }
        bytes
    }

    #[test]
    fn round_trips_short_stream() {
        let indices: Vec<u8> = (0..64u8).map(|i| i % 4).collect();
        let bytes = encode(2, &indices);
        assert_eq!(decode(2, &bytes, indices.len()).unwrap(), indices);
    }

    #[test]
    fn round_trips_min_code_size_8() {
        let indices: Vec<u8> = (0..1000u32).map(|i| ((i * 37) % 256) as u8).collect();
        let bytes = encode(8, &indices);
        assert_eq!(decode(8, &bytes, indices.len()).unwrap(), indices);
    }

    #[test]
    fn round_trips_across_width_changes() {
        // 5000 indices over 256 colours forces the dictionary past 512, 1024 and 2048
        // entries, so the encoder emits codes at 9, 10, 11 and 12 bits.
        let indices: Vec<u8> = (0..5000u32).map(|i| ((i * 91) % 256) as u8).collect();
        let bytes = encode(8, &indices);
        assert_eq!(decode(8, &bytes, indices.len()).unwrap(), indices);
    }

    #[test]
    fn round_trips_single_index() {
        assert_eq!(decode(2, &encode(2, &[3]), 1).unwrap(), vec![3]);
    }

    #[test]
    fn clear_code_resets_the_dictionary() {
        // clear, literal 1, literal 2, clear, literal 3, end. The stream uses the
        // standard GIF widths: after the second literal the decoder has added one
        // entry and stays at 3 bits, so the second clear is 3 bits wide.
        let codes = [(4, 3), (1, 3), (2, 3), (4, 3), (3, 3), (5, 3)];
        let bytes = raw_codes(&codes);
        assert_eq!(decode(2, &bytes, 3).unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn rejects_invalid_code_size() {
        for min in [0u8, 1, 9, 12] {
            assert!(matches!(
                decode(min, &[], 1),
                Err(Error::Corrupt("gif: invalid LZW code size"))
            ));
        }
    }

    #[test]
    fn rejects_first_code_that_is_not_a_literal() {
        // code 6 is the first free dictionary code and may not start a stream.
        let bytes = raw_codes(&[(6, 3)]);
        assert!(matches!(
            decode(2, &bytes, 1),
            Err(Error::Corrupt("gif: invalid LZW code"))
        ));
    }

    #[test]
    fn rejects_code_above_the_dictionary() {
        let bytes = raw_codes(&[(1, 3), (7, 3)]);
        assert!(matches!(
            decode(2, &bytes, 2),
            Err(Error::Corrupt("gif: invalid LZW code"))
        ));
    }

    #[test]
    fn rejects_truncated_stream() {
        let bytes = raw_codes(&[(1, 3)]);
        assert!(matches!(
            decode(2, &bytes, 4),
            Err(Error::Corrupt("gif: truncated image data"))
        ));
    }

    #[test]
    fn ignores_extra_indices_after_a_full_frame() {
        let bytes = raw_codes(&[(1, 3), (2, 3), (3, 3), (0, 3)]);
        assert_eq!(decode(2, &bytes, 2).unwrap(), vec![1, 2]);
    }

    #[test]
    fn accepts_a_missing_end_of_information_code() {
        let bytes = raw_codes(&[(1, 3), (2, 3)]);
        assert_eq!(decode(2, &bytes, 2).unwrap(), vec![1, 2]);
    }
}
