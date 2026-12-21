//! Stream filters. Image codecs are left out: no text goes through them.

use primateria_core::{Error, Result};

use crate::object::is_space;

const TOO_BIG: Error = Error::LimitExceeded("input bytes");

/// zlib data. The checksum is not checked, as in other readers: some
/// producers leave it out or get it wrong. The Deflate stream must be whole.
pub(crate) fn flate(data: &[u8], max: usize) -> Result<Vec<u8>> {
    use miniz_oxide::inflate::{decompress_to_vec_with_limit, TINFLStatus};
    let deflated = data.get(2..).unwrap_or_default();
    decompress_to_vec_with_limit(deflated, max).map_err(|err| match err.status {
        TINFLStatus::HasMoreOutput => TOO_BIG,
        _ => Error::Corrupt("pdf: bad Flate data"),
    })
}

/// LZW with 9 to 12-bit codes, most significant bit first. With `early`, codes
/// widen one entry before the table needs it.
pub(crate) fn lzw(data: &[u8], early: bool, max: usize) -> Result<Vec<u8>> {
    const CLEAR: usize = 256;
    const END: usize = 257;
    const BAD: Error = Error::Corrupt("pdf: bad LZW data");
    let mut out: Vec<u8> = Vec::new();
    // Where each entry from 258 is in `out`: its start and length.
    let mut table: Vec<(usize, usize)> = Vec::new();
    let mut previous: Option<(usize, usize)> = None;
    let (mut bits, mut count) = (0u32, 0u32);
    for &byte in data {
        bits = bits << 8 | u32::from(byte);
        count += 8;
        let next = 258 + table.len() + usize::from(previous.is_some()) + usize::from(early);
        let width = match next {
            ..=511 => 9,
            512..=1023 => 10,
            1024..=2047 => 11,
            _ => 12,
        };
        if count < width {
            continue;
        }
        count -= width;
        let code = (bits >> count) as usize & ((1 << width) - 1);
        bits &= (1 << count) - 1;
        if code == END {
            break;
        }
        if code == CLEAR {
            table.clear();
            previous = None;
            continue;
        }
        // The entry this code completes: the previous string and one byte more.
        if let Some((start, len)) = previous {
            if table.len() < 4096 - 258 {
                table.push((start, len + 1));
            }
        }
        let start = out.len();
        if code < CLEAR {
            out.push(code as u8);
        } else {
            let &(from, len) = table.get(code - 258).ok_or(BAD)?;
            if len > max - start {
                return Err(TOO_BIG);
            }
            // Byte by byte: the entry just added ends with this string's first byte.
            for i in from..from + len {
                out.push(out[i]);
            }
        }
        if out.len() > max {
            return Err(TOO_BIG);
        }
        previous = Some((start, out.len() - start));
    }
    Ok(out)
}

pub(crate) fn run_length(data: &[u8], max: usize) -> Result<Vec<u8>> {
    const BAD: Error = Error::Corrupt("pdf: bad RunLength data");
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(&length) = data.get(at) {
        at += 1;
        match usize::from(length) {
            128 => break,
            n @ 0..=127 => {
                out.extend_from_slice(data.get(at..=at + n).ok_or(BAD)?);
                at += n + 1;
            }
            n => {
                let &byte = data.get(at).ok_or(BAD)?;
                out.resize(out.len() + 257 - n, byte);
                at += 1;
            }
        }
        if out.len() > max {
            return Err(TOO_BIG);
        }
    }
    Ok(out)
}

pub(crate) fn ascii_hex(data: &[u8]) -> Result<Vec<u8>> {
    let mut digits = Vec::new();
    for &byte in data.iter().take_while(|&&b| b != b'>') {
        if !is_space(byte) {
            let digit = char::from(byte).to_digit(16);
            digits.push(digit.ok_or(Error::Corrupt("pdf: bad ASCIIHex data"))? as u8);
        }
    }
    Ok(digits
        .chunks(2)
        .map(|pair| pair[0] << 4 | pair.get(1).copied().unwrap_or(0))
        .collect())
}

pub(crate) fn ascii_85(data: &[u8]) -> Result<Vec<u8>> {
    const BAD: Error = Error::Corrupt("pdf: bad ASCII85 data");
    let mut out = Vec::new();
    let (mut group, mut count) = (0u32, 0usize);
    for &byte in data.iter().take_while(|&&b| b != b'~') {
        match byte {
            b'z' if count == 0 => out.extend([0; 4]),
            b'!'..=b'u' => {
                group = group
                    .checked_mul(85)
                    .and_then(|group| group.checked_add(u32::from(byte - b'!')))
                    .ok_or(BAD)?;
                count += 1;
                if count == 5 {
                    out.extend(group.to_be_bytes());
                    (group, count) = (0, 0);
                }
            }
            _ if is_space(byte) => {}
            _ => return Err(BAD),
        }
    }
    if count == 1 {
        return Err(BAD);
    }
    if count > 0 {
        // A short last group is padded with `u`, the highest digit.
        for _ in count..5 {
            group = group.wrapping_mul(85).wrapping_add(84);
        }
        out.extend_from_slice(&group.to_be_bytes()[..count - 1]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flate_needs_no_checksum_but_the_whole_stream() {
        let zlib = miniz_oxide::deflate::compress_to_vec_zlib(b"some text, some text", 6);
        let bare = &zlib[..zlib.len() - 4];
        assert_eq!(flate(bare, 100).unwrap(), b"some text, some text");
        assert!(matches!(
            flate(&bare[..8], 100),
            Err(Error::Corrupt("pdf: bad Flate data"))
        ));
        assert!(matches!(flate(&zlib, 5), Err(Error::LimitExceeded(_))));
        assert!(flate(b"", 5).is_err());
    }

    /// The example of ISO 32000-1, 7.4.4.2.
    #[test]
    fn lzw_reads_the_example_of_the_specification() {
        let coded = [0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01];
        let text = [45, 45, 45, 45, 45, 65, 45, 45, 45, 66];
        assert_eq!(lzw(&coded, true, 100).unwrap(), text);
        assert!(matches!(lzw(&coded, true, 4), Err(Error::LimitExceeded(_))));
    }

    /// Codes as an encoder writes them: one table entry per code after the first.
    fn lzw_literals(data: &[u8], early: usize) -> Vec<u8> {
        let (mut out, mut bits, mut count, mut next) = (Vec::new(), 0u64, 0, 258);
        let codes = std::iter::once(256)
            .chain(data.iter().map(|&b| usize::from(b)))
            .chain([257]);
        for (i, code) in codes.enumerate() {
            let width = (usize::BITS - (next + early).leading_zeros()).clamp(9, 12);
            bits = bits << width | code as u64;
            count += width;
            while count >= 8 {
                count -= 8;
                out.push((bits >> count) as u8);
            }
            if i > 0 {
                next += 1;
            }
        }
        out.push((bits << (8 - count)) as u8);
        out
    }

    #[test]
    fn lzw_codes_widen_at_the_right_entry() {
        let data: Vec<u8> = (0..3000u32).map(|i| (i * 7 % 251) as u8).collect();
        for early in [0, 1] {
            let coded = lzw_literals(&data, early);
            assert_eq!(lzw(&coded, early == 1, 4000).unwrap(), data, "{early}");
        }
    }

    #[test]
    fn text_filters_and_run_length() {
        assert_eq!(ascii_hex(b"48 65\n6C6c 7>zz").unwrap(), b"Hellp");
        assert!(ascii_hex(b"4x").is_err());
        assert_eq!(ascii_85(b"87cUR\nD]i,\"Ebo80~>").unwrap(), b"Hello World!");
        assert_eq!(ascii_85(b"z5l~>").unwrap(), b"\0\0\0\0A");
        assert!(ascii_85(b"!").is_err());
        assert!(ascii_85(b"uuuuu").is_err());
        assert_eq!(
            run_length(&[2, b'a', b'b', b'c', 254, b'x', 128, 9], 100).unwrap(),
            b"abcxxx"
        );
        assert!(run_length(&[5, 1], 100).is_err());
        assert!(matches!(
            run_length(&[129, 0], 10),
            Err(Error::LimitExceeded(_))
        ));
    }
}
