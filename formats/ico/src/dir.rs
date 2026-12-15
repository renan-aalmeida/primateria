//! `ICONDIR` and `ICONDIRENTRY` parsing, shared by the probe and the decoder.

/// `ICONDIR`: reserved, type and count, 16 bits each.
pub(crate) const HEADER_LEN: usize = 6;
/// One `ICONDIRENTRY`.
pub(crate) const ENTRY_LEN: usize = 16;
/// `idType` of a cursor (`.cur`); an icon is 1.
pub(crate) const TYPE_CUR: u16 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Width and height in pixels; a stored 0 means 256.
    pub width: u32,
    pub height: u32,
    /// `wBitCount` for an icon; 0 for a cursor, whose field holds the hotspot.
    pub bit_count: u16,
    pub size: u32,
    pub offset: u32,
}

impl Entry {
    fn parse(bytes: &[u8; ENTRY_LEN], kind: u16) -> Entry {
        let side = |byte: u8| if byte == 0 { 256 } else { u32::from(byte) };
        let le32 = |at: usize| {
            u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        Entry {
            width: side(bytes[0]),
            height: side(bytes[1]),
            bit_count: if kind == TYPE_CUR {
                0
            } else {
                u16::from_le_bytes([bytes[6], bytes[7]])
            },
            size: le32(8),
            offset: le32(12),
        }
    }

    pub(crate) fn area(&self) -> u32 {
        self.width * self.height
    }

    /// The entry's image data; `None` when `offset + size` is past the input.
    pub(crate) fn payload<'a>(&self, input: &'a [u8]) -> Option<&'a [u8]> {
        let start = usize::try_from(self.offset).ok()?;
        let end = start.checked_add(usize::try_from(self.size).ok()?)?;
        input.get(start..end)
    }
}

/// `(type, count)` when the `ICONDIR` has reserved 0, type 1 (ICO) or 2 (CUR)
/// and a count of at least 1.
pub(crate) fn header(input: &[u8]) -> Option<(u16, usize)> {
    let field = |at: usize| Some(u16::from_le_bytes([*input.get(at)?, *input.get(at + 1)?]));
    let (reserved, kind, count) = (field(0)?, field(2)?, field(4)?);
    (reserved == 0 && matches!(kind, 1 | TYPE_CUR) && count >= 1).then_some((kind, count.into()))
}

/// The `count` directory entries; `None` when they run past the input.
pub(crate) fn entries(
    input: &[u8],
    kind: u16,
    count: usize,
) -> Option<impl Iterator<Item = Entry> + '_> {
    let directory = input.get(HEADER_LEN..HEADER_LEN + count * ENTRY_LEN)?;
    Some(
        directory
            .as_chunks::<ENTRY_LEN>()
            .0
            .iter()
            .map(move |bytes| Entry::parse(bytes, kind)),
    )
}
