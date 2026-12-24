//! WOFF2: the tables of a font, some of them transformed, all compressed as one with Brotli.

use primateria_core::{Error, Font, Limits, Result};

use crate::brotli;
use crate::bytes::{Reader, CUT};
use crate::glyf;
use crate::sfnt;

pub(crate) const MAGIC: &[u8; 4] = b"wOF2";
const HEAD: usize = 48;

/// The tags that the directory writes as their place in this list.
const TAGS: [&[u8; 4]; 63] = [
    b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm",
    b"glyf", b"loca", b"prep", b"CFF ", b"VORG", b"EBDT", b"EBLC", b"gasp", b"hdmx", b"kern",
    b"LTSH", b"PCLT", b"VDMX", b"vhea", b"vmtx", b"BASE", b"GDEF", b"GPOS", b"GSUB", b"EBSC",
    b"JSTF", b"MATH", b"CBDT", b"CBLC", b"COLR", b"CPAL", b"SVG ", b"sbix", b"acnt", b"avar",
    b"bdat", b"bloc", b"bsln", b"cvar", b"fdsc", b"feat", b"fmtx", b"fvar", b"gvar", b"hsty",
    b"just", b"lcar", b"mort", b"morx", b"opbd", b"prop", b"trak", b"Zapf", b"Silf", b"Glat",
    b"Gloc", b"Feat", b"Sill",
];

/// A line of the directory.
struct Entry {
    tag: [u8; 4],
    transformed: bool,
    /// The size of the table.
    len: usize,
    /// The size of its bytes in the file, before Brotli.
    stored: usize,
}

pub(crate) fn read(input: &[u8], limits: &Limits) -> Result<Font> {
    let mut reader = Reader(input);
    if reader.array()? != *MAGIC {
        return Err(Error::Corrupt("woff2: bad signature"));
    }
    let flavor = reader.array()?;
    sfnt::check_flavor(flavor)?;
    let input = input.get(..reader.len()?).ok_or(CUT)?;
    let count = reader.u16()?;
    reader.take(6)?;
    let packed = reader.len()?;
    let mut reader = Reader(input);
    reader.take(HEAD)?;
    let entries = (0..count)
        .map(|_| entry(&mut reader))
        .collect::<Result<Vec<_>>>()?;
    sfnt::check_total(entries.iter().map(|entry| entry.stored), limits)?;
    let stored = entries.iter().map(|entry| entry.stored).sum();
    let data = brotli::decompress(reader.take(packed)?, stored)?;

    let mut rest = Reader(&data);
    let mut tables = Vec::with_capacity(entries.len());
    let mut long = None;
    let mut loca = None;
    let mut metrics = None;
    for entry in &entries {
        let bytes = rest.take(entry.stored)?;
        if !entry.transformed {
            tables.push((entry.tag, bytes.to_vec()));
            continue;
        }
        match &entry.tag {
            b"glyf" => {
                let (is_long, glyf, offsets) = glyf::restore(bytes)?;
                tables.push((entry.tag, glyf));
                (long, loca) = (Some(is_long), Some(offsets));
            }
            b"hmtx" => metrics = Some(bytes),
            _ => {}
        }
    }
    let entry = |tag: &[u8; 4]| entries.iter().find(|entry| entry.tag == *tag);
    let is_transformed = |tag| entry(tag).is_some_and(|entry| entry.transformed);
    if is_transformed(b"glyf") != is_transformed(b"loca") {
        return Err(Error::Corrupt("woff2: glyf and loca do not match"));
    }
    if let (Some(loca), Some(entry)) = (loca, entry(b"loca")) {
        if entry.stored != 0 || entry.len != loca.len() {
            return Err(Error::Corrupt("woff2: bad size of loca"));
        }
        tables.push((*b"loca", loca));
    }
    let mut font = sfnt::font(flavor, tables)?;
    if long.is_some_and(|long| long != has_long_offsets(&font)) {
        return Err(Error::Corrupt("woff2: glyf and head do not match"));
    }
    if let Some(metrics) = metrics {
        let table = restore_metrics(metrics, &font).ok_or(Error::Corrupt("woff2: bad hmtx"))?;
        font.tables.push((*b"hmtx", table));
        font = sfnt::font(flavor, font.tables)?;
    }
    Ok(font)
}

fn entry(reader: &mut Reader) -> Result<Entry> {
    let flags = reader.u8()?;
    let tag = match TAGS.get(usize::from(flags & 63)) {
        Some(tag) => **tag,
        None => reader.array()?,
    };
    let len = read_base128(reader)?;
    let transformed = match (&tag, flags >> 6) {
        (b"glyf" | b"loca", 0) | (b"hmtx", 1) => true,
        (b"glyf" | b"loca", 3) => false,
        (b"glyf" | b"loca", _) | (_, 1..) => {
            return Err(Error::Corrupt("woff2: unknown transform"));
        }
        _ => false,
    };
    let stored = if transformed {
        read_base128(reader)?
    } else {
        len
    };
    Ok(Entry {
        tag,
        transformed,
        len,
        stored,
    })
}

/// Whether `head` says that `loca` has offsets of 32 bits.
fn has_long_offsets(font: &Font) -> bool {
    font.table(b"head").and_then(|head| head.get(50..52)) == Some(&[0, 1])
}

/// Rebuilds `hmtx`, from which the left side bearings are missing that are the least `x` of
/// their glyph.
fn restore_metrics(metrics: &[u8], font: &Font) -> Option<Vec<u8>> {
    let mut reader = Reader(metrics);
    let missing = reader.u8().ok()?;
    if !(1..=3).contains(&missing) {
        return None;
    }
    let glyf = font.table(b"glyf")?;
    let offsets = glyf::offsets(font.table(b"loca")?, has_long_offsets(font));
    let count = usize::from(Reader(font.table(b"hhea")?.get(34..)?).u16().ok()?);
    let glyphs = offsets
        .len()
        .checked_sub(1)
        .filter(|glyphs| *glyphs >= count)?;
    let mut widths = Reader(reader.take(2 * count).ok()?);
    let mut out = Vec::with_capacity(4 * count + 2 * (glyphs - count));
    for (at, pair) in offsets.windows(2).enumerate() {
        let bit = if at < count { 1 } else { 2 };
        if let Ok(width) = widths.array::<2>() {
            out.extend_from_slice(&width);
        }
        let bearing: [u8; 2] = if missing & bit == 0 {
            reader.array().ok()?
        } else if pair[0] >= pair[1] {
            [0; 2]
        } else {
            Reader(glyf.get(pair[0]..pair[1])?.get(2..)?).array().ok()?
        };
        out.extend_from_slice(&bearing);
    }
    reader.0.is_empty().then_some(out)
}

pub(crate) fn write(font: &Font) -> Result<Vec<u8>> {
    let mut tables = sfnt::tables(font, true)?;
    let size = sfnt::size(&tables);
    let place =
        |tables: &[sfnt::Table], tag: &[u8; 4]| tables.iter().position(|table| table.tag == *tag);
    let mut glyphs = None;
    if let (Some(glyf), Some(loca)) = (place(&tables, b"glyf"), place(&tables, b"loca")) {
        let loca = tables.remove(loca);
        // A table that cannot be transformed is written as it is.
        let long = has_long_offsets(font);
        let exact = glyph_count(font).map(|count| (count + 1) * if long { 4 } else { 2 });
        if exact == Some(loca.bytes.len()) {
            glyphs = glyf::transform(&tables[glyf].bytes, &loca.bytes, long).ok();
        }
        // Readers expect one right after the other.
        tables.insert(glyf + 1, loca);
    }

    let mut directory = Vec::new();
    let mut data = Vec::new();
    for table in &tables {
        let known = TAGS.iter().position(|tag| **tag == table.tag);
        let is_outlines = [b"glyf", b"loca"].contains(&&table.tag);
        let version = if is_outlines && glyphs.is_none() {
            3
        } else {
            0
        };
        directory.push(known.unwrap_or(63) as u8 | version << 6);
        if known.is_none() {
            directory.extend_from_slice(&table.tag);
        }
        write_base128(&mut directory, table.bytes.len() as u32);
        let start = data.len();
        match (&table.tag, &glyphs) {
            (b"glyf", Some(glyphs)) => data.extend_from_slice(glyphs),
            (b"loca", Some(_)) => {}
            _ => data.extend_from_slice(&table.bytes),
        }
        if is_outlines && glyphs.is_some() {
            write_base128(&mut directory, (data.len() - start) as u32);
        }
    }
    let packed = brotli::compress(&data);

    let len = (HEAD + directory.len() + packed.len()).next_multiple_of(4);
    let mut out = Vec::with_capacity(len);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&font.flavor);
    out.extend_from_slice(&(len as u32).to_be_bytes());
    // After the number of tables, two bytes of zero.
    out.extend_from_slice(&((tables.len() as u32) << 16).to_be_bytes());
    out.extend_from_slice(&(size as u32).to_be_bytes());
    out.extend_from_slice(&(packed.len() as u32).to_be_bytes());
    // The version, and nowhere for metadata and private data.
    out.resize(HEAD, 0);
    out.extend_from_slice(&directory);
    out.extend_from_slice(&packed);
    out.resize(len, 0);
    Ok(out)
}

fn glyph_count(font: &Font) -> Option<usize> {
    let count = Reader(font.table(b"maxp")?.get(4..)?).u16().ok()?;
    Some(count.into())
}

/// The `UIntBase128` of WOFF2: 7 bits in each byte, the highest first.
fn write_base128(out: &mut Vec<u8>, value: u32) {
    let last = value.checked_ilog2().unwrap_or(0) / 7;
    for at in (0..=last).rev() {
        let more = if at > 0 { 128 } else { 0 };
        out.push(more | (value >> (7 * at) & 127) as u8);
    }
}

fn read_base128(reader: &mut Reader) -> Result<usize> {
    const BAD: Error = Error::Corrupt("woff2: bad number");
    let mut value: u32 = 0;
    for at in 0..5 {
        let byte = reader.u8()?;
        if at == 0 && byte == 128 || value >> 25 != 0 {
            return Err(BAD);
        }
        value = value << 7 | u32::from(byte & 127);
        if byte & 128 == 0 {
            return Ok(value as usize);
        }
    }
    Err(BAD)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_bearings_are_the_left_edge_of_the_glyph() {
        let glyph = |left: u8| [0, 1, 0, left, 0, 0, 0, 0, 0, 0];
        let tables = vec![
            (*b"glyf", [glyph(5), glyph(6), glyph(7)].concat()),
            (*b"loca", [0, 0, 0, 5, 0, 5, 0, 10, 0, 15].to_vec()),
            (*b"hhea", [[0; 34].as_slice(), &[0, 2]].concat()),
        ];
        let font = Font::new([0, 1, 0, 0], tables);
        let widths = [1, 0, 2, 0];
        for (missing, given, bearings) in [
            (3, [].as_slice(), [5, 0, 6, 7]),
            (1, &[0, 8, 0, 9], [5, 0, 8, 9]),
            (2, &[0, 8, 0, 9], [8, 9, 6, 7]),
        ] {
            let metrics = [[missing].as_slice(), &widths, given].concat();
            let [a, b, c, d] = bearings;
            let table = [1, 0, 0, a, 2, 0, 0, b, 0, c, 0, d];
            assert_eq!(restore_metrics(&metrics, &font).unwrap(), table);
            assert!(restore_metrics(&metrics[..metrics.len() - 1], &font).is_none());
            assert!(restore_metrics(&[&metrics[..], &[0]].concat(), &font).is_none());
        }
        assert!(restore_metrics(&[0, 1, 0, 2, 0], &font).is_none());
    }

    #[test]
    fn base128_numbers_have_one_form() {
        for (value, bytes) in [
            (0, [0].as_slice()),
            (63, &[0x3f]),
            (127, &[0x7f]),
            (128, &[0x81, 0]),
            (u32::MAX, &[0x8f, 0xff, 0xff, 0xff, 0x7f]),
        ] {
            let mut out = Vec::new();
            write_base128(&mut out, value);
            assert_eq!(out, bytes);
            assert_eq!(read_base128(&mut Reader(bytes)).unwrap(), value as usize);
        }
        for bad in [
            [0x80, 0x3f].as_slice(),
            &[0x90, 0x80, 0x80, 0x80, 0],
            &[0x8f, 0xff, 0xff, 0xff, 0xff, 0x7f],
            &[0x81],
        ] {
            assert!(read_base128(&mut Reader(bad)).is_err(), "{bad:?}");
        }
    }
}
