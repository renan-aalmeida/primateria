//! TTF and OTF: a directory of tables and the tables.

use std::borrow::Cow;

use primateria_core::{Error, Font, Limits, Result};

use crate::bytes::{Reader, CUT};

pub(crate) const COLLECTION: &[u8; 4] = b"ttcf";

/// Whether these are the outlines of a font that this crate handles.
pub(crate) fn check_flavor(flavor: [u8; 4]) -> Result<()> {
    match &flavor {
        [0, 1, 0, 0] | b"true" | b"OTTO" => Ok(()),
        COLLECTION => Err(Error::UnsupportedFeature("font: collections")),
        b"typ1" => Err(Error::UnsupportedFeature(
            "font: PostScript in a TrueType file",
        )),
        _ => Err(Error::Corrupt("font: bad signature")),
    }
}

/// Checks the size that all the tables would have together: files may say anything, and
/// may give the same bytes to many tables.
pub(crate) fn check_total(lens: impl Iterator<Item = usize>, limits: &Limits) -> Result<()> {
    let total = lens.fold(0, |total: usize, len| total.saturating_add(len));
    if total > limits.max_input_bytes {
        return Err(Error::LimitExceeded("font: size of the tables"));
    }
    Ok(())
}

/// The font of these tables, if it has any and no two with the same name.
pub(crate) fn font(flavor: [u8; 4], tables: Vec<([u8; 4], Vec<u8>)>) -> Result<Font> {
    let font = Font::new(flavor, tables);
    if font.tables.is_empty() {
        return Err(Error::Corrupt("font: no tables"));
    }
    if font.tables.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(Error::Corrupt("font: two tables with the same name"));
    }
    Ok(font)
}

pub(crate) fn read(input: &[u8], limits: &Limits) -> Result<Font> {
    let mut reader = Reader(input);
    let flavor = reader.array()?;
    check_flavor(flavor)?;
    let count = reader.u16()?;
    reader.take(6)?;
    let mut tables = Vec::new();
    for _ in 0..count {
        let tag: [u8; 4] = reader.array()?;
        let _checksum = reader.u32()?;
        let (offset, len) = (reader.len()?, reader.len()?);
        let bytes = input.get(offset..).and_then(|rest| rest.get(..len));
        tables.push((tag, bytes.ok_or(CUT)?));
    }
    check_total(tables.iter().map(|(_, bytes)| bytes.len()), limits)?;
    let tables = tables.into_iter().map(|(tag, bytes)| (tag, bytes.to_vec()));
    font(flavor, tables.collect())
}

/// A table as it goes into a file.
pub(crate) struct Table<'a> {
    pub(crate) tag: [u8; 4],
    pub(crate) bytes: Cow<'a, [u8]>,
    pub(crate) checksum: u32,
}

/// The size of the header and of the directory of a file with this many tables.
fn head_len(tables: usize) -> usize {
    12 + 16 * tables
}

/// The tables of a font by tag, with their checksums and that of the whole file. `DSIG` is
/// left out: it signs the bytes of the file that the font was in. `lossless` sets the flag
/// that says that the font has been through a transform, as WOFF2 asks.
pub(crate) fn tables(font: &Font, lossless: bool) -> Result<Vec<Table<'_>>> {
    check_flavor(font.flavor)?;
    let mut tables: Vec<Table> = font
        .tables
        .iter()
        .filter(|(tag, _)| tag != b"DSIG")
        .map(|(tag, bytes)| Table {
            tag: *tag,
            bytes: Cow::Borrowed(bytes),
            checksum: 0,
        })
        .collect();
    tables.sort_by_key(|table| table.tag);
    // More tables would not fit the fields that help a binary search.
    if tables.len() >= 4096 || i32::try_from(size(&tables)).is_err() {
        return Err(Error::LimitExceeded("font: size of the tables"));
    }
    let is_head = |table: &&mut Table| table.tag == *b"head" && table.bytes.len() >= 18;
    if let Some(head) = tables.iter_mut().find(is_head) {
        let bytes = head.bytes.to_mut();
        bytes[8..12].fill(0);
        bytes[16] |= if lossless { 1 << 3 } else { 0 };
    }
    for table in &mut tables {
        table.checksum = checksum(&table.bytes);
    }
    let whole = tables
        .iter()
        .fold(checksum(&directory(font.flavor, &tables)), |sum, table| {
            sum.wrapping_add(table.checksum)
        });
    if let Some(head) = tables.iter_mut().find(is_head) {
        let adjustment = 0xb1b0_afba_u32.wrapping_sub(whole);
        head.bytes.to_mut()[8..12].copy_from_slice(&adjustment.to_be_bytes());
    }
    Ok(tables)
}

/// The size of the TTF file with these tables.
pub(crate) fn size(tables: &[Table]) -> usize {
    let lens = tables
        .iter()
        .map(|table| table.bytes.len().next_multiple_of(4));
    head_len(tables.len()) + lens.sum::<usize>()
}

fn directory(flavor: [u8; 4], tables: &[Table]) -> Vec<u8> {
    let mut out = Vec::with_capacity(head_len(tables.len()));
    let count = tables.len() as u16;
    // The largest power of two in the count.
    let power = count.checked_ilog2().unwrap_or(0) as u16;
    let range = 16 << power;
    out.extend_from_slice(&flavor);
    for value in [count, range, power, (16 * count).saturating_sub(range)] {
        out.extend_from_slice(&value.to_be_bytes());
    }
    let mut offset = head_len(tables.len());
    for table in tables {
        out.extend_from_slice(&table.tag);
        for value in [table.checksum, offset as u32, table.bytes.len() as u32] {
            out.extend_from_slice(&value.to_be_bytes());
        }
        offset += table.bytes.len().next_multiple_of(4);
    }
    out
}

pub(crate) fn write(font: &Font) -> Result<Vec<u8>> {
    let tables = tables(font, false)?;
    let mut out = directory(font.flavor, &tables);
    out.reserve_exact(size(&tables) - out.len());
    for table in &tables {
        out.extend_from_slice(&table.bytes);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Ok(out)
}

/// The sum of the 32-bit numbers in `bytes`, with zeros at the end if some are missing.
pub(crate) fn checksum(bytes: &[u8]) -> u32 {
    bytes.chunks(4).fold(0, |sum, chunk| {
        let mut number = [0; 4];
        number[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(number))
    })
}
