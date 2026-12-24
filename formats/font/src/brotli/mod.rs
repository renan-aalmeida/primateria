//! Brotli (RFC 7932), the compression of WOFF2.
//!
//! `dictionary.bin` is the static dictionary of the RFC's Appendix A, taken from its text.
//! It is also in google/brotli, whose licence is in the file `LICENSE` next to it.

mod codes;
mod cost;
mod decode;
mod dictionary;
mod encode;
mod matches;
mod parse;
mod split;

pub(crate) use decode::decompress;
pub(crate) use encode::compress;

/// The base and the extra bits of each insert length code.
const INSERT: [(u32, u32); 24] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 1),
    (8, 1),
    (10, 2),
    (14, 2),
    (18, 3),
    (26, 3),
    (34, 4),
    (50, 4),
    (66, 5),
    (98, 5),
    (130, 6),
    (194, 7),
    (322, 8),
    (578, 9),
    (1090, 10),
    (2114, 12),
    (6210, 14),
    (22594, 24),
];

/// The base and the extra bits of each copy length code.
const COPY: [(u32, u32); 24] = [
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 1),
    (12, 1),
    (14, 2),
    (18, 2),
    (22, 3),
    (30, 3),
    (38, 4),
    (54, 4),
    (70, 5),
    (102, 5),
    (134, 6),
    (198, 7),
    (326, 8),
    (582, 9),
    (1094, 10),
    (2118, 24),
];

/// The base and the extra bits of each block count code.
const COUNT: [(u32, u32); 26] = [
    (1, 2),
    (5, 2),
    (9, 2),
    (13, 2),
    (17, 3),
    (25, 3),
    (33, 3),
    (41, 3),
    (49, 4),
    (65, 4),
    (81, 4),
    (97, 4),
    (113, 5),
    (145, 5),
    (177, 5),
    (209, 5),
    (241, 6),
    (305, 6),
    (369, 7),
    (497, 8),
    (753, 9),
    (1265, 10),
    (2289, 11),
    (4337, 12),
    (8433, 13),
    (16625, 24),
];

/// The order in which the lengths of the code length code are written.
const CODE_LENGTHS: [usize; 18] = [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];

/// What the short distance codes 4 to 9 add to the last distance, and 10 to 15 to the one
/// before it.
const NEAR: [i32; 6] = [-1, 1, -2, 2, -3, 3];

/// The last four distances at the start of a stream, the newest first.
const FIRST_DISTANCES: [u32; 4] = [4, 11, 15, 16];

/// The parts of the UTF8 and signed contexts that a byte gives: `Lut0`, `Lut1` and `Lut2`.
static LUT: [[u8; 256]; 3] = luts();

const fn luts() -> [[u8; 256]; 3] {
    // Columns of 16 for the printable half of `Lut0`, divided by 4.
    const ASCII: &[u8; 96] = b"\x02\x03\x04\x03\x03\x05\x03\x04\x06\x07\x03\x03\x08\x03\x09\x03\
\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x0b\x08\x08\x06\x0a\x07\x03\
\x03\x0c\x0d\x0d\x0d\x0c\x0d\x0d\x0d\x0c\x0d\x0d\x0d\x0d\x0d\x0c\
\x0d\x0d\x0d\x0d\x0d\x0c\x0d\x0d\x0d\x0d\x0d\x06\x03\x07\x03\x03\
\x03\x0e\x0f\x0f\x0f\x0e\x0f\x0f\x0f\x0e\x0f\x0f\x0f\x0f\x0f\x0e\
\x0f\x0f\x0f\x0f\x0f\x0e\x0f\x0f\x0f\x0f\x0f\x06\x03\x07\x03\x00";
    let mut luts = [[0; 256]; 3];
    let mut at = 0;
    while at < 256 {
        let byte = at as u8;
        luts[0][at] = match byte {
            b'\t' | b'\n' | b'\r' => 4,
            0..=31 => 0,
            32..=127 => ASCII[at - 32] * 4,
            128..=191 => byte & 1,
            192..=255 => 2 | byte & 1,
        };
        luts[1][at] = match byte {
            b'a'..=b'z' => 3,
            b'0'..=b'9' | b'A'..=b'Z' | 224..=255 => 2,
            33..=126 => 1,
            _ => 0,
        };
        luts[2][at] = match byte {
            0 => 0,
            1..=15 => 1,
            16..=63 => 2,
            64..=127 => 3,
            128..=191 => 4,
            192..=239 => 5,
            240..=254 => 6,
            255 => 7,
        };
        at += 1;
    }
    luts
}

/// The context of a literal, 0 to 63, from the byte before it and the one before that. The
/// modes are LSB6, MSB6, UTF8 and signed.
fn context(mode: u8, last: u8, before: u8) -> usize {
    let (last, before) = (usize::from(last), usize::from(before));
    match mode {
        0 => last & 63,
        1 => last >> 2,
        2 => usize::from(LUT[0][last] | LUT[1][before]),
        _ => usize::from(LUT[2][last] << 3 | LUT[2][before]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As in the RFC's Appendix C.
    pub(super) fn crc32(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(!0, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
                (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())
            })
        })
    }

    #[test]
    fn the_context_tables_are_those_of_the_rfc() {
        let crcs = LUT.map(|lut| crc32(&lut));
        assert_eq!(crcs, [0x8e91_efb7, 0xd01a_32f4, 0x0dd7_a0d6]);
    }

    #[test]
    fn the_codes_leave_no_gaps() {
        for codes in [&INSERT[..], &COPY, &COUNT] {
            for pair in codes.windows(2) {
                assert_eq!(pair[0].0 + (1 << pair[0].1), pair[1].0);
            }
        }
    }
}
