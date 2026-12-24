//! Tag/type constants and typed IFD accessors.

use primateria_core::{Error, Result};

use crate::header::{self, ByteOrder, HEADER_LEN};

pub(crate) const NEW_SUBFILE_TYPE: u16 = 254;
pub(crate) const IMAGE_WIDTH: u16 = 256;
pub(crate) const IMAGE_LENGTH: u16 = 257;
pub(crate) const BITS_PER_SAMPLE: u16 = 258;
pub(crate) const COMPRESSION: u16 = 259;
pub(crate) const PHOTOMETRIC: u16 = 262;
pub(crate) const FILL_ORDER: u16 = 266;
pub(crate) const STRIP_OFFSETS: u16 = 273;
pub(crate) const ORIENTATION: u16 = 274;
pub(crate) const SAMPLES_PER_PIXEL: u16 = 277;
pub(crate) const ROWS_PER_STRIP: u16 = 278;
pub(crate) const STRIP_BYTE_COUNTS: u16 = 279;
pub(crate) const X_RESOLUTION: u16 = 282;
pub(crate) const Y_RESOLUTION: u16 = 283;
pub(crate) const PLANAR_CONFIGURATION: u16 = 284;
pub(crate) const RESOLUTION_UNIT: u16 = 296;
pub(crate) const PREDICTOR: u16 = 317;
pub(crate) const COLOR_MAP: u16 = 320;
pub(crate) const TILE_WIDTH: u16 = 322;
pub(crate) const TILE_LENGTH: u16 = 323;
pub(crate) const TILE_OFFSETS: u16 = 324;
pub(crate) const TILE_BYTE_COUNTS: u16 = 325;
pub(crate) const EXTRA_SAMPLES: u16 = 338;
pub(crate) const SAMPLE_FORMAT: u16 = 339;
pub(crate) const YCBCR_COEFFICIENTS: u16 = 529;
pub(crate) const YCBCR_SUBSAMPLING: u16 = 530;
pub(crate) const REFERENCE_BLACK_WHITE: u16 = 532;
pub(crate) const ICC_PROFILE: u16 = 34675;

pub(crate) const TYPE_BYTE: u16 = 1; // size 1
pub(crate) const TYPE_ASCII: u16 = 2; // size 1
pub(crate) const TYPE_SHORT: u16 = 3; // size 2
pub(crate) const TYPE_LONG: u16 = 4; // size 4
pub(crate) const TYPE_RATIONAL: u16 = 5; // size 8
pub(crate) const TYPE_SBYTE: u16 = 6; // size 1
pub(crate) const TYPE_UNDEFINED: u16 = 7; // size 1
pub(crate) const TYPE_SSHORT: u16 = 8; // size 2
pub(crate) const TYPE_SLONG: u16 = 9; // size 4
pub(crate) const TYPE_SRATIONAL: u16 = 10; // size 8
pub(crate) const TYPE_FLOAT: u16 = 11; // size 4
pub(crate) const TYPE_DOUBLE: u16 = 12; // size 8

#[derive(Debug, Clone, Copy)]
pub(crate) struct Entry {
    pub tag: u16,
    pub field_type: u16,
    pub count: u32,
    /// The 4-byte value field decoded with the file's byte order.
    pub value: u32,
    /// The 4 raw bytes, for inline SHORT reads.
    pub raw: [u8; 4],
}

pub(crate) struct Ifd<'a> {
    input: &'a [u8],
    order: ByteOrder,
    entries: Vec<Entry>,
    /// The offset of the next IFD; 0 after the last.
    pub(crate) next: u32,
}

impl<'a> Ifd<'a> {
    /// `Corrupt("tiff: ifd offset")`, `Corrupt("tiff: ifd entry count")`,
    /// `Corrupt("tiff: tag type")` or `Corrupt("tiff: truncated data")`.
    pub(crate) fn parse(input: &'a [u8], order: ByteOrder, offset: u32) -> Result<Self> {
        if offset < HEADER_LEN as u32 {
            return Err(Error::Corrupt("tiff: ifd offset"));
        }
        let offset = offset as usize;
        let count_end = offset
            .checked_add(2)
            .ok_or(Error::Corrupt("tiff: ifd offset"))?;
        if count_end > input.len() {
            return Err(Error::Corrupt("tiff: ifd offset"));
        }
        let count = usize::from(header::read_u16(input, offset, order)?);
        if count > header::MAX_IFD_ENTRIES {
            return Err(Error::Corrupt("tiff: ifd entry count"));
        }
        let total = count
            .checked_mul(12)
            .and_then(|bytes| bytes.checked_add(2 + 4))
            .and_then(|bytes| offset.checked_add(bytes))
            .ok_or(Error::Corrupt("tiff: ifd entry count"))?;
        if total > input.len() {
            return Err(Error::Corrupt("tiff: ifd entry count"));
        }

        let mut entries = Vec::with_capacity(count);
        for index in 0..count {
            let base = offset + 2 + index * 12;
            let tag = header::read_u16(input, base, order)?;
            let field_type = header::read_u16(input, base + 2, order)?;
            let count = header::read_u32(input, base + 4, order)?;
            let raw: [u8; 4] = header::slice(input, base + 8, 4)?
                .try_into()
                .map_err(|_| Error::Corrupt("tiff: truncated data"))?;
            let value = order.read_u32(raw);

            let type_size = type_size(field_type).ok_or(Error::Corrupt("tiff: tag type"))?;
            let byte_size = u64::from(count) * type_size;
            if byte_size > 4 {
                let end = u64::from(value)
                    .checked_add(byte_size)
                    .ok_or(Error::Corrupt("tiff: truncated data"))?;
                if end > input.len() as u64 {
                    return Err(Error::Corrupt("tiff: truncated data"));
                }
            }
            entries.push(Entry {
                tag,
                field_type,
                count,
                value,
                raw,
            });
        }

        let next = header::read_u32(input, offset + 2 + count * 12, order)?;
        Ok(Ifd {
            input,
            order,
            entries,
            next,
        })
    }

    /// First occurrence wins; later duplicates are ignored.
    pub(crate) fn find(&self, tag: u16) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.tag == tag)
    }

    pub(crate) fn contains(&self, tag: u16) -> bool {
        self.find(tag).is_some()
    }

    pub(crate) fn scalar_u32(&self, tag: u16) -> Result<Option<u32>> {
        Ok(self
            .scalars_u32(tag)?
            .and_then(|values| values.first().copied()))
    }

    pub(crate) fn scalars_u16(&self, tag: u16) -> Result<Option<Vec<u16>>> {
        let Some(entry) = self.find(tag) else {
            return Ok(None);
        };
        if entry.field_type != TYPE_SHORT {
            return Err(Error::Corrupt("tiff: tag type"));
        }
        let data = self.entry_bytes(entry)?;
        let mut values = Vec::with_capacity(entry.count as usize);
        for chunk in data.as_chunks::<2>().0 {
            values.push(self.order.read_u16(*chunk));
        }
        Ok(Some(values))
    }

    pub(crate) fn scalars_u32(&self, tag: u16) -> Result<Option<Vec<u32>>> {
        let Some(entry) = self.find(tag) else {
            return Ok(None);
        };
        let data = self.entry_bytes(entry)?;
        let values = match entry.field_type {
            TYPE_SHORT => {
                let mut values = Vec::with_capacity(entry.count as usize);
                for chunk in data.as_chunks::<2>().0 {
                    values.push(u32::from(self.order.read_u16(*chunk)));
                }
                values
            }
            TYPE_LONG => {
                let mut values = Vec::with_capacity(entry.count as usize);
                for chunk in data.as_chunks::<4>().0 {
                    values.push(self.order.read_u32(*chunk));
                }
                values
            }
            _ => return Err(Error::Corrupt("tiff: tag type")),
        };
        Ok(Some(values))
    }

    /// The raw bytes of a BYTE or UNDEFINED tag.
    pub(crate) fn bytes(&self, tag: u16) -> Result<Option<&[u8]>> {
        let Some(entry) = self.find(tag) else {
            return Ok(None);
        };
        if !matches!(entry.field_type, TYPE_BYTE | TYPE_UNDEFINED) {
            return Err(Error::Corrupt("tiff: tag type"));
        }
        self.entry_bytes(entry).map(Some)
    }

    /// RATIONAL values as `numerator / denominator`; a zero denominator is
    /// `Corrupt("tiff: rational")`.
    pub(crate) fn rationals(&self, tag: u16) -> Result<Option<Vec<f64>>> {
        let Some(entry) = self.find(tag) else {
            return Ok(None);
        };
        if entry.field_type != TYPE_RATIONAL {
            return Err(Error::Corrupt("tiff: tag type"));
        }
        let data = self.entry_bytes(entry)?;
        let mut values = Vec::with_capacity(entry.count as usize);
        for &[a, b, c, d, e, f, g, h] in data.as_chunks::<8>().0 {
            let numerator = self.order.read_u32([a, b, c, d]);
            let denominator = self.order.read_u32([e, f, g, h]);
            if denominator == 0 {
                return Err(Error::Corrupt("tiff: rational"));
            }
            values.push(f64::from(numerator) / f64::from(denominator));
        }
        Ok(Some(values))
    }

    fn entry_bytes<'b>(&'b self, entry: &'b Entry) -> Result<&'b [u8]> {
        let type_size = type_size(entry.field_type).ok_or(Error::Corrupt("tiff: tag type"))?;
        let size = usize::try_from(u64::from(entry.count) * type_size)
            .map_err(|_| Error::Corrupt("tiff: truncated data"))?;
        if size <= 4 {
            entry
                .raw
                .get(..size)
                .ok_or(Error::Corrupt("tiff: truncated data"))
        } else {
            let offset =
                usize::try_from(entry.value).map_err(|_| Error::Corrupt("tiff: truncated data"))?;
            header::slice(self.input, offset, size)
        }
    }
}

pub(crate) fn type_size(field_type: u16) -> Option<u64> {
    Some(match field_type {
        TYPE_BYTE | TYPE_ASCII | TYPE_SBYTE | TYPE_UNDEFINED => 1,
        TYPE_SHORT | TYPE_SSHORT => 2,
        TYPE_LONG | TYPE_SLONG | TYPE_FLOAT => 4,
        TYPE_RATIONAL | TYPE_SRATIONAL | TYPE_DOUBLE => 8,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(tag: u16, field_type: u16, count: u32, value: u32) -> [u8; 12] {
        let mut out = [0u8; 12];
        out[0..2].copy_from_slice(&tag.to_le_bytes());
        out[2..4].copy_from_slice(&field_type.to_le_bytes());
        out[4..8].copy_from_slice(&count.to_le_bytes());
        out[8..12].copy_from_slice(&value.to_le_bytes());
        out
    }

    fn inline(tag: u16, field_type: u16, count: u32, raw: [u8; 4]) -> [u8; 12] {
        let value = u32::from_le_bytes(raw);
        let mut out = entry(tag, field_type, count, value);
        out[8..12].copy_from_slice(&raw);
        out
    }

    fn build(entries: &[[u8; 12]], next: u32) -> Vec<u8> {
        let mut out = b"II\x2A\x00\x08\x00\x00\x00".to_vec();
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for entry in entries {
            out.extend_from_slice(entry);
        }
        out.extend_from_slice(&next.to_le_bytes());
        out
    }

    fn parse(bytes: &[u8]) -> Result<Ifd<'_>> {
        Ifd::parse(bytes, ByteOrder::Little, 8)
    }

    #[test]
    fn ifd_reads_entries_in_order_and_ignores_next() {
        let bytes = build(
            &[
                entry(IMAGE_WIDTH, TYPE_LONG, 1, 8),
                entry(IMAGE_LENGTH, TYPE_LONG, 1, 9),
            ],
            0xDEAD_BEEF,
        );
        let ifd = parse(&bytes).expect("ifd");
        assert_eq!(ifd.entries.len(), 2);
        assert_eq!(ifd.entries[0].tag, IMAGE_WIDTH);
        assert_eq!(ifd.entries[1].tag, IMAGE_LENGTH);
    }

    #[test]
    fn ifd_rejects_offset_below_header() {
        let bytes = build(&[entry(IMAGE_WIDTH, TYPE_LONG, 1, 8)], 0);
        assert!(matches!(
            Ifd::parse(&bytes, ByteOrder::Little, 4),
            Err(Error::Corrupt("tiff: ifd offset"))
        ));
    }

    #[test]
    fn ifd_rejects_offset_past_end() {
        let bytes = build(&[entry(IMAGE_WIDTH, TYPE_LONG, 1, 8)], 0);
        assert!(matches!(
            Ifd::parse(&bytes, ByteOrder::Little, 1000),
            Err(Error::Corrupt("tiff: ifd offset"))
        ));
    }

    #[test]
    fn ifd_rejects_entry_count_above_4096() {
        let mut bytes = b"II\x2A\x00\x08\x00\x00\x00".to_vec();
        bytes.extend_from_slice(&4097u16.to_le_bytes());
        assert!(matches!(
            parse(&bytes),
            Err(Error::Corrupt("tiff: ifd entry count"))
        ));
    }

    #[test]
    fn ifd_rejects_entries_past_end() {
        let mut bytes = b"II\x2A\x00\x08\x00\x00\x00".to_vec();
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&entry(IMAGE_WIDTH, TYPE_LONG, 1, 8));
        assert!(matches!(
            parse(&bytes),
            Err(Error::Corrupt("tiff: ifd entry count"))
        ));
    }

    #[test]
    fn ifd_rejects_unknown_tag_type() {
        let bytes = build(&[entry(IMAGE_WIDTH, 13, 1, 8)], 0);
        assert!(matches!(
            parse(&bytes),
            Err(Error::Corrupt("tiff: tag type"))
        ));
    }

    #[test]
    fn ifd_rejects_out_of_line_value_past_end() {
        let bytes = build(&[entry(BITS_PER_SAMPLE, TYPE_SHORT, 3, u32::MAX)], 0);
        assert!(matches!(
            parse(&bytes),
            Err(Error::Corrupt("tiff: truncated data"))
        ));
    }

    #[test]
    fn ifd_keeps_exactly_four_bytes_inline() {
        let bytes = build(&[inline(BITS_PER_SAMPLE, TYPE_SHORT, 2, [8, 0, 8, 0])], 0);
        let ifd = parse(&bytes).expect("ifd");
        assert_eq!(
            ifd.scalars_u16(BITS_PER_SAMPLE).expect("values"),
            Some(vec![8, 8])
        );
    }

    #[test]
    fn first_occurrence_of_a_duplicate_tag_wins() {
        let bytes = build(
            &[
                entry(IMAGE_WIDTH, TYPE_LONG, 1, 8),
                entry(IMAGE_WIDTH, TYPE_LONG, 1, 9),
            ],
            0,
        );
        let ifd = parse(&bytes).expect("ifd");
        assert_eq!(ifd.scalar_u32(IMAGE_WIDTH).expect("width"), Some(8));
    }

    #[test]
    fn scalar_reads_short_and_long() {
        let bytes = build(
            &[
                inline(IMAGE_WIDTH, TYPE_SHORT, 1, [4, 0, 0, 0]),
                entry(IMAGE_LENGTH, TYPE_LONG, 1, 7),
            ],
            0,
        );
        let ifd = parse(&bytes).expect("ifd");
        assert_eq!(ifd.scalar_u32(IMAGE_WIDTH).expect("width"), Some(4));
        assert_eq!(ifd.scalar_u32(IMAGE_LENGTH).expect("height"), Some(7));

        // Big-endian variants.
        let mut be = b"MM\x00\x2A\x00\x00\x00\x08".to_vec();
        be.extend_from_slice(&2u16.to_be_bytes());
        let mut short = [0u8; 12];
        short[0..2].copy_from_slice(&IMAGE_WIDTH.to_be_bytes());
        short[2..4].copy_from_slice(&TYPE_SHORT.to_be_bytes());
        short[4..8].copy_from_slice(&1u32.to_be_bytes());
        short[8..10].copy_from_slice(&4u16.to_be_bytes());
        be.extend_from_slice(&short);
        let mut long = [0u8; 12];
        long[0..2].copy_from_slice(&IMAGE_LENGTH.to_be_bytes());
        long[2..4].copy_from_slice(&TYPE_LONG.to_be_bytes());
        long[4..8].copy_from_slice(&1u32.to_be_bytes());
        long[8..12].copy_from_slice(&7u32.to_be_bytes());
        be.extend_from_slice(&long);
        be.extend_from_slice(&0u32.to_be_bytes());
        let ifd = Ifd::parse(&be, ByteOrder::Big, 8).expect("ifd");
        assert_eq!(ifd.scalar_u32(IMAGE_WIDTH).expect("width"), Some(4));
        assert_eq!(ifd.scalar_u32(IMAGE_LENGTH).expect("height"), Some(7));
    }

    #[test]
    fn getters_reject_wrong_types() {
        let bytes = build(
            &[
                entry(IMAGE_WIDTH, TYPE_LONG, 1, 8),
                entry(IMAGE_LENGTH, TYPE_ASCII, 1, 0),
            ],
            0,
        );
        let ifd = parse(&bytes).expect("ifd");
        assert!(matches!(
            ifd.scalars_u16(IMAGE_WIDTH),
            Err(Error::Corrupt("tiff: tag type"))
        ));
        assert!(matches!(
            ifd.scalars_u32(IMAGE_LENGTH),
            Err(Error::Corrupt("tiff: tag type"))
        ));
    }

    #[test]
    fn arrays_read_inline_and_out_of_line() {
        let mut bytes = build(
            &[
                inline(IMAGE_WIDTH, TYPE_SHORT, 2, [1, 0, 2, 0]),
                entry(STRIP_OFFSETS, TYPE_LONG, 3, 0),
            ],
            0,
        );
        // Append the out-of-line LONG array and point the second entry at it.
        let offset = bytes.len() as u32;
        bytes.extend_from_slice(&10u32.to_le_bytes());
        bytes.extend_from_slice(&20u32.to_le_bytes());
        bytes.extend_from_slice(&30u32.to_le_bytes());
        let second_entry_value = 8 + 2 + 12 + 8;
        bytes[second_entry_value..second_entry_value + 4].copy_from_slice(&offset.to_le_bytes());

        let ifd = parse(&bytes).expect("ifd");
        assert_eq!(
            ifd.scalars_u32(IMAGE_WIDTH).expect("inline"),
            Some(vec![1, 2])
        );
        assert_eq!(
            ifd.scalars_u32(STRIP_OFFSETS).expect("out of line"),
            Some(vec![10, 20, 30])
        );
    }
}
