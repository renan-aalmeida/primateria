//! Byte order, the 8-byte header and bounds-checked readers.

use primateria_core::{Error, Result};

/// Length of the classic TIFF header.
pub(crate) const HEADER_LEN: usize = 8;
pub(crate) const CLASSIC_MAGIC: u16 = 42;
pub(crate) const BIG_TIFF_MAGIC: u16 = 43;
pub(crate) const MAX_IFD_ENTRIES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ByteOrder {
    Little,
    Big,
}

impl ByteOrder {
    pub(crate) fn read_u16(self, bytes: [u8; 2]) -> u16 {
        match self {
            ByteOrder::Little => u16::from_le_bytes(bytes),
            ByteOrder::Big => u16::from_be_bytes(bytes),
        }
    }

    pub(crate) fn read_u32(self, bytes: [u8; 4]) -> u32 {
        match self {
            ByteOrder::Little => u32::from_le_bytes(bytes),
            ByteOrder::Big => u32::from_be_bytes(bytes),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Header {
    pub order: ByteOrder,
    /// Set for magic 43; `parse_header` rejects BigTIFF before returning, so an
    /// `Ok` header always carries `false`. Kept because the design names it.
    #[allow(dead_code)]
    pub big_tiff: bool,
    pub first_ifd: u32,
}

/// Byte order first, then magic, then the first-IFD offset.
///
/// `Corrupt("tiff: invalid byte order")`, `Corrupt("tiff: truncated data")`,
/// `UnsupportedFeature("tiff: BigTIFF")` or `Corrupt("tiff: invalid magic")`.
pub(crate) fn parse_header(input: &[u8]) -> Result<Header> {
    if input.len() < 4 {
        return Err(Error::Corrupt("tiff: truncated data"));
    }
    let first = read_u8(input, 0)?;
    let second = read_u8(input, 1)?;
    let order = match (first, second) {
        (b'I', b'I') => ByteOrder::Little,
        (b'M', b'M') => ByteOrder::Big,
        _ => return Err(Error::Corrupt("tiff: invalid byte order")),
    };
    let magic = read_u16(input, 2, order)?;
    let big_tiff = match magic {
        CLASSIC_MAGIC => false,
        BIG_TIFF_MAGIC => return Err(Error::UnsupportedFeature("tiff: BigTIFF")),
        _ => return Err(Error::Corrupt("tiff: invalid magic")),
    };
    if input.len() < HEADER_LEN {
        return Err(Error::Corrupt("tiff: truncated data"));
    }
    let first_ifd = read_u32(input, 4, order)?;
    Ok(Header {
        order,
        big_tiff,
        first_ifd,
    })
}

/// One-byte read; part of the bounds-checked reader surface.
pub(crate) fn read_u8(input: &[u8], offset: usize) -> Result<u8> {
    slice(input, offset, 1)?
        .first()
        .copied()
        .ok_or(Error::Corrupt("tiff: truncated data"))
}

pub(crate) fn read_u16(input: &[u8], offset: usize, order: ByteOrder) -> Result<u16> {
    let bytes: [u8; 2] = slice(input, offset, 2)?
        .try_into()
        .map_err(|_| Error::Corrupt("tiff: truncated data"))?;
    Ok(order.read_u16(bytes))
}

pub(crate) fn read_u32(input: &[u8], offset: usize, order: ByteOrder) -> Result<u32> {
    let bytes: [u8; 4] = slice(input, offset, 4)?
        .try_into()
        .map_err(|_| Error::Corrupt("tiff: truncated data"))?;
    Ok(order.read_u32(bytes))
}

pub(crate) fn slice(input: &[u8], offset: usize, len: usize) -> Result<&[u8]> {
    let end = offset
        .checked_add(len)
        .ok_or(Error::Corrupt("tiff: truncated data"))?;
    input
        .get(offset..end)
        .ok_or(Error::Corrupt("tiff: truncated data"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_little_endian_header() {
        let header = parse_header(b"II\x2A\x00\x08\x00\x00\x00").expect("header");
        assert_eq!(header.order, ByteOrder::Little);
        assert!(!header.big_tiff);
        assert_eq!(header.first_ifd, 8);
    }

    #[test]
    fn parses_big_endian_header() {
        let header = parse_header(b"MM\x00\x2A\x00\x00\x00\x10").expect("header");
        assert_eq!(header.order, ByteOrder::Big);
        assert!(!header.big_tiff);
        assert_eq!(header.first_ifd, 16);
    }

    #[test]
    fn rejects_invalid_byte_order() {
        assert!(matches!(
            parse_header(b"XX*\0\0\0\0\0"),
            Err(Error::Corrupt("tiff: invalid byte order"))
        ));
    }

    #[test]
    fn rejects_bigtiff_magic() {
        assert!(matches!(
            parse_header(b"II\x2B\x00\x08\x00\x00\x00"),
            Err(Error::UnsupportedFeature("tiff: BigTIFF"))
        ));
    }

    #[test]
    fn rejects_invalid_magic() {
        assert!(matches!(
            parse_header(b"II\x29\x00\x08\x00\x00\x00"),
            Err(Error::Corrupt("tiff: invalid magic"))
        ));
    }

    #[test]
    fn truncated_header_is_truncated_data() {
        assert!(matches!(
            parse_header(b"II*\0"),
            Err(Error::Corrupt("tiff: truncated data"))
        ));
        assert!(matches!(
            parse_header(b"II"),
            Err(Error::Corrupt("tiff: truncated data"))
        ));
    }

    #[test]
    fn read_helpers_reject_out_of_range() {
        let input = [1u8, 2, 3, 4];
        for error in [
            read_u8(&input, 4).unwrap_err(),
            read_u16(&input, 3, ByteOrder::Little).unwrap_err(),
            read_u32(&input, 1, ByteOrder::Little).unwrap_err(),
            slice(&input, 2, 3).unwrap_err(),
            read_u8(&input, usize::MAX).unwrap_err(),
            read_u16(&input, usize::MAX, ByteOrder::Big).unwrap_err(),
            read_u32(&input, usize::MAX, ByteOrder::Big).unwrap_err(),
            slice(&input, usize::MAX, 1).unwrap_err(),
        ] {
            assert!(matches!(error, Error::Corrupt("tiff: truncated data")));
        }
    }

    #[test]
    fn byte_order_reads_both_ways() {
        assert_eq!(ByteOrder::Little.read_u16([0x34, 0x12]), 0x1234);
        assert_eq!(ByteOrder::Big.read_u16([0x12, 0x34]), 0x1234);
        assert_eq!(
            ByteOrder::Little.read_u32([0x78, 0x56, 0x34, 0x12]),
            0x1234_5678
        );
        assert_eq!(
            ByteOrder::Big.read_u32([0x12, 0x34, 0x56, 0x78]),
            0x1234_5678
        );
    }
}
