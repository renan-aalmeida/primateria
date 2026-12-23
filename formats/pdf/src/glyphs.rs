//! The glyphs that the fonts of every PDF reader lack: other letters of the Latin
//! script, Greek and Cyrillic from Liberation Sans, symbols and emoji from Noto. A file
//! has a font of those it shows.

use std::collections::HashMap;
use std::sync::LazyLock;

/// See `fonts/build.py`, which makes it.
const PACKED: &[u8] = include_bytes!("glyphs.bin");

/// What no outline goes past: left, foot, right, top.
pub(crate) const BOX: [i16; 4] = [-1000, -600, 2000, 1600];

pub(crate) struct Glyph {
    pub(crate) char: char,
    /// In thousandths of the size.
    pub(crate) width: u16,
    /// As in a `glyf` table. Empty for a space, and for what is not seen at all.
    outline: Vec<u8>,
}

pub(crate) static GLYPHS: LazyLock<Vec<Glyph>> = LazyLock::new(|| {
    let data = miniz_oxide::inflate::decompress_to_vec_zlib(PACKED).unwrap_or_default();
    let count = data.first_chunk().map_or(0, |&n| u16::from_le_bytes(n));
    let count = usize::from(count);
    let columns = data.get(2..).unwrap_or_default();
    let (chars, columns) = columns.split_at(4 * count);
    let (widths, columns) = columns.split_at(2 * count);
    let (lengths, mut outlines) = columns.split_at(4 * 2 * count);
    let number = |bytes: &[u8]| u16::from_le_bytes([bytes[0], bytes[1]]);
    let chars = chars.chunks_exact(4).map(|c| {
        let char = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        char::from_u32(char).unwrap_or(char::REPLACEMENT_CHARACTER)
    });
    let glyph = |(char, width)| Glyph {
        char,
        width: number(width),
        outline: Vec::new(),
    };
    let mut glyphs: Vec<Glyph> = chars.zip(widths.chunks_exact(2)).map(glyph).collect();
    // The first part of every outline, then the second of each.
    for (i, length) in lengths.chunks_exact(2).enumerate() {
        let (part, rest) = outlines.split_at(number(length).into());
        glyphs[i % count].outline.extend(part);
        outlines = rest;
    }
    glyphs
});

/// The place of a character's glyph in `GLYPHS`.
pub(crate) fn place(c: char) -> Option<u16> {
    static PLACES: LazyLock<HashMap<char, u16>> =
        LazyLock::new(|| GLYPHS.iter().map(|glyph| glyph.char).zip(0..).collect());
    PLACES.get(&c).copied()
}

/// A TrueType file with the tables a PDF needs. The first of `places` is glyph 1; glyph 0
/// is for characters a font does not have, and shows nothing.
pub(crate) fn font_file(places: &[u16]) -> Vec<u8> {
    let count = places.len() as u16 + 1;
    let (mut glyf, mut loca, mut hmtx) = (Vec::new(), vec![0; 8], vec![0; 4]);
    let (mut points, mut contours) = (0, 0);
    for &place in places {
        let Glyph { width, outline, .. } = &GLYPHS[usize::from(place)];
        let short = |at: usize| {
            outline
                .get(at..at + 2)
                .map_or(0, |b| u16::from_be_bytes([b[0], b[1]]))
        };
        // How many contours, the left edge, and from byte 10 the last point of each contour.
        let here = short(0);
        contours = contours.max(here);
        if here > 0 {
            points = points.max(short(8 + 2 * usize::from(here)) + 1);
        }
        hmtx.extend(width.to_be_bytes());
        hmtx.extend(short(2).to_be_bytes());
        glyf.extend(outline);
        glyf.resize(glyf.len().next_multiple_of(4), 0);
        loca.extend((glyf.len() as u32).to_be_bytes());
    }

    let shorts =
        |values: &[u16]| -> Vec<u8> { values.iter().flat_map(|v| v.to_be_bytes()).collect() };
    let [left, foot, right, top] = BOX.map(|edge| edge as u16);
    // Version 1, revision 1, the sum of the file, a magic number, no flags, 1000 units to
    // the em, no dates, the box, no style, 8 pixels at the least, long offsets.
    let head = [
        1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 0, 1000, 0, 0, 0, 0, 0, 0, 0, 0, left, foot, right, top,
        0, 8, 2, 1, 0,
    ];
    // Version 1, the height above and below the line, no gap, the widest, the edges, an
    // upright caret, and how many widths there are.
    let hhea = [
        1, 0, top, foot, 0, right, left, 0, right, 1, 0, 0, 0, 0, 0, 0, 0, count,
    ];
    // Version 1, the most points and contours, and nothing of what hints would need.
    let maxp = [
        1, 0, count, points, contours, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    let tables = [
        (b"glyf", glyf),
        (b"head", shorts(&head)),
        (b"hhea", shorts(&hhea)),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", shorts(&maxp)),
    ];

    let sum = |bytes: &[u8]| -> u32 {
        let words = bytes.chunks(4).map(|word| {
            let mut whole = [0; 4];
            whole[..word.len()].copy_from_slice(word);
            u32::from_be_bytes(whole)
        });
        words.fold(0, u32::wrapping_add)
    };
    // TrueType, 6 tables, and three numbers for searching them.
    let mut file = shorts(&[1, 0, 6, 64, 2, 32]);
    let mut at = file.len() + 16 * tables.len();
    for (tag, table) in &tables {
        file.extend(*tag);
        for number in [sum(table), at as u32, table.len() as u32] {
            file.extend(number.to_be_bytes());
        }
        at += table.len().next_multiple_of(4);
    }
    let head = file.len() + tables[0].1.len();
    for (_, table) in &tables {
        file.extend(table);
        file.resize(file.len().next_multiple_of(4), 0);
    }
    let rest = 0xB1B0_AFBA_u32.wrapping_sub(sum(&file));
    file[head + 8..head + 12].copy_from_slice(&rest.to_be_bytes());
    file
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::win_ansi;

    /// Catches a `glyphs.bin` that does not go with this module or with `BOX`.
    #[test]
    fn every_glyph_is_whole() {
        assert!(GLYPHS.len() > 8000);
        for (glyph, at) in GLYPHS.iter().zip(0..) {
            assert_eq!(
                place(glyph.char),
                Some(at),
                "{:?} is there twice",
                glyph.char
            );
            assert_eq!(win_ansi(glyph.char), None, "{:?}", glyph.char);
            let shorts: Vec<i16> = glyph
                .outline
                .chunks_exact(2)
                .map(|b| i16::from_be_bytes([b[0], b[1]]))
                .collect();
            if let [contours, left, foot, right, top, ..] = shorts[..] {
                assert!(
                    contours > 0 && left <= right && foot <= top,
                    "{:?}",
                    glyph.char
                );
                assert!(
                    BOX[0] <= left && BOX[1] <= foot && right <= BOX[2] && top <= BOX[3],
                    "{:?}",
                    glyph.char
                );
            } else {
                assert!(glyph.outline.is_empty(), "{:?}", glyph.char);
            }
        }
    }

    /// As the format wants it: readers may refuse a font whose sums are wrong.
    #[test]
    fn the_sum_of_a_font_file_is_the_magic_number() {
        let file = font_file(&[place('ż').unwrap(), place('🦀').unwrap()]);
        let words = file
            .chunks_exact(4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
        assert_eq!(words.fold(0, u32::wrapping_add), 0xB1B0_AFBA);
        assert_eq!(file.len() % 4, 0);
    }
}
