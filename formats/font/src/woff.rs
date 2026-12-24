//! WOFF: the tables of a font, each one compressed with zlib.

use miniz_oxide::deflate::compress_to_vec_zlib;
use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit;
use primateria_core::{Error, Font, Limits, Result};

use crate::bytes::{Reader, CUT};
use crate::sfnt;

pub(crate) const MAGIC: &[u8; 4] = b"wOFF";
const HEAD: usize = 44;
const ENTRY: usize = 20;

pub(crate) fn read(input: &[u8], limits: &Limits) -> Result<Font> {
    let mut reader = Reader(input);
    if reader.array()? != *MAGIC {
        return Err(Error::Corrupt("woff: bad signature"));
    }
    let flavor = reader.array()?;
    sfnt::check_flavor(flavor)?;
    let input = input.get(..reader.len()?).ok_or(CUT)?;
    let count = reader.u16()?;
    let mut reader = Reader(input);
    reader.take(HEAD)?;
    let mut tables = Vec::new();
    for _ in 0..count {
        let tag: [u8; 4] = reader.array()?;
        let (offset, packed, len) = (reader.len()?, reader.len()?, reader.len()?);
        let _checksum = reader.u32()?;
        let bytes = input.get(offset..).and_then(|rest| rest.get(..packed));
        tables.push((tag, bytes.ok_or(CUT)?, len));
    }
    sfnt::check_total(tables.iter().map(|(.., len)| *len), limits)?;
    let unpack = |(tag, bytes, len): ([u8; 4], &[u8], usize)| {
        if bytes.len() == len {
            return Ok((tag, bytes.to_vec()));
        }
        match decompress_to_vec_zlib_with_limit(bytes, len) {
            Ok(table) if table.len() == len => Ok((tag, table)),
            _ => Err(Error::Corrupt("woff: bad compressed table")),
        }
    };
    let tables = tables.into_iter().map(unpack).collect::<Result<_>>()?;
    sfnt::font(flavor, tables)
}

pub(crate) fn write(font: &Font) -> Result<Vec<u8>> {
    let tables = sfnt::tables(font, false)?;
    let mut entries = Vec::with_capacity(tables.len() * ENTRY);
    let mut data = Vec::new();
    let start = HEAD + tables.len() * ENTRY;
    for table in &tables {
        let packed = compress_to_vec_zlib(&table.bytes, 9);
        // As long as the table means that it is not compressed.
        let bytes = if packed.len() < table.bytes.len() {
            &packed
        } else {
            &table.bytes[..]
        };
        entries.extend_from_slice(&table.tag);
        let lens = [start + data.len(), bytes.len(), table.bytes.len()];
        for value in lens
            .map(|len| len as u32)
            .into_iter()
            .chain([table.checksum])
        {
            entries.extend_from_slice(&value.to_be_bytes());
        }
        data.extend_from_slice(bytes);
        data.resize(data.len().next_multiple_of(4), 0);
    }

    let mut out = Vec::with_capacity(start + data.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&font.flavor);
    out.extend_from_slice(&((start + data.len()) as u32).to_be_bytes());
    out.extend_from_slice(&(tables.len() as u32).to_be_bytes()[2..]);
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&(sfnt::size(&tables) as u32).to_be_bytes());
    // The version, and nowhere for metadata and private data.
    out.resize(HEAD, 0);
    out.extend_from_slice(&entries);
    out.extend_from_slice(&data);
    Ok(out)
}
