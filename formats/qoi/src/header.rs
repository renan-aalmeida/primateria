//! The 14-byte header, the op tags and the index hash, shared by both directions.

use primateria_core::{Error, Result};

pub(crate) const MAGIC: &[u8; 4] = b"qoif";
pub(crate) const HEADER_LEN: usize = 14;
pub(crate) const END_MARKER: [u8; 8] = [0, 0, 0, 0, 0, 0, 0, 1];

pub(crate) const OP_INDEX: u8 = 0x00;
pub(crate) const OP_DIFF: u8 = 0x40;
pub(crate) const OP_LUMA: u8 = 0x80;
pub(crate) const OP_RUN: u8 = 0xC0;
pub(crate) const OP_RGB: u8 = 0xFE;
pub(crate) const OP_RGBA: u8 = 0xFF;
/// Longest `QOI_OP_RUN`: lengths 63 and 64 would be the RGB and RGBA tags.
pub(crate) const MAX_RUN: u8 = 62;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    pub width: u32,
    pub height: u32,
    /// 3 or 4.
    pub channels: u8,
    /// 0 (sRGB with linear alpha) or 1 (all channels linear).
    pub colorspace: u8,
}

/// `Corrupt("qoi: bad signature")` without `qoif`; `Corrupt("qoi: truncated
/// data")` under 14 bytes; `Corrupt("qoi: invalid channels")` unless 3 or 4;
/// `Corrupt("qoi: invalid colorspace")` unless 0 or 1. Zero dimensions pass
/// here: `Limits::check_dimensions` rejects them.
pub(crate) fn parse_header(input: &[u8]) -> Result<Header> {
    if !input.starts_with(MAGIC) {
        return Err(Error::Corrupt("qoi: bad signature"));
    }
    let header = input
        .get(..HEADER_LEN)
        .ok_or(Error::Corrupt("qoi: truncated data"))?;
    let be32 = |at: usize| {
        u32::from_be_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
    };
    let (channels, colorspace) = (header[12], header[13]);
    if !matches!(channels, 3 | 4) {
        return Err(Error::Corrupt("qoi: invalid channels"));
    }
    if colorspace > 1 {
        return Err(Error::Corrupt("qoi: invalid colorspace"));
    }
    Ok(Header {
        width: be32(4),
        height: be32(8),
        channels,
        colorspace,
    })
}

/// Slot of `px` in the 64-entry index: `(r * 3 + g * 5 + b * 7 + a * 11) % 64`.
pub(crate) fn hash([r, g, b, a]: [u8; 4]) -> usize {
    (usize::from(r) * 3 + usize::from(g) * 5 + usize::from(b) * 7 + usize::from(a) * 11) % 64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(width: u32, height: u32, channels: u8, colorspace: u8) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[channels, colorspace]);
        bytes
    }

    #[test]
    fn reads_big_endian_dimensions_and_both_bytes() {
        let parsed = parse_header(&header(0x0102_0304, 0x0506_0708, 4, 1)).unwrap();
        assert_eq!(
            parsed,
            Header {
                width: 0x0102_0304,
                height: 0x0506_0708,
                channels: 4,
                colorspace: 1,
            }
        );
    }

    #[test]
    fn rejects_each_bad_field() {
        let cases: [(Vec<u8>, &str); 5] = [
            (b"qoiF".to_vec(), "qoi: bad signature"),
            (header(1, 1, 4, 0)[..13].to_vec(), "qoi: truncated data"),
            (header(1, 1, 2, 0), "qoi: invalid channels"),
            (header(1, 1, 5, 0), "qoi: invalid channels"),
            (header(1, 1, 3, 2), "qoi: invalid colorspace"),
        ];
        for (bytes, message) in cases {
            assert!(
                matches!(parse_header(&bytes), Err(Error::Corrupt(m)) if m == message),
                "{message}"
            );
        }
    }

    #[test]
    fn hash_matches_the_spec_formula() {
        assert_eq!(hash([0, 0, 0, 255]), 53);
        assert_eq!(hash([0, 0, 0, 0]), 0);
        assert_eq!(hash([10, 20, 30, 255]), 9);
        assert_eq!(hash([255, 255, 255, 255]), (255 * 26) % 64);
    }
}
