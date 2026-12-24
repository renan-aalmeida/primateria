//! The tags of an M4A file, in iTunes' `ilst` box.

use primateria_core::tags::{genre, push};

use crate::container::{find, need, Boxes};
use crate::encoder::atom;

/// What a value's type says: UTF-8, or numbers whose meaning the item knows.
const TEXT: u32 = 1;
const NUMBERS: u32 = 0;

/// The items with a name of their own.
const ITEMS: [(&[u8; 4], &str); 10] = [
    (b"\xA9nam", "TITLE"),
    (b"\xA9ART", "ARTIST"),
    (b"\xA9alb", "ALBUM"),
    (b"aART", "ALBUMARTIST"),
    (b"\xA9day", "DATE"),
    (b"\xA9gen", "GENRE"),
    (b"\xA9wrt", "COMPOSER"),
    (b"\xA9cmt", "COMMENT"),
    (b"\xA9lyr", "LYRICS"),
    (b"cprt", "COPYRIGHT"),
];

/// A number of how many: the item, its name and its length.
const COUNTS: [(&[u8; 4], &str, usize); 2] =
    [(b"trkn", "TRACKNUMBER", 8), (b"disk", "DISCNUMBER", 6)];

/// The tags of the file, or those before what is damaged.
pub(crate) fn read(input: &[u8]) -> Vec<(String, String)> {
    let mut tags = Vec::new();
    let list = need(input, &[b"moov", b"udta", b"meta"]).and_then(|meta| {
        // A version and flags come first.
        need(meta.get(4..).unwrap_or_default(), &[b"ilst"])
    });
    let mut items = Boxes {
        rest: list.unwrap_or_default(),
    };
    while let Ok(Some((kind, item))) = items.next() {
        let free_name = match &kind {
            // A version and flags again.
            b"----" => find(item, b"name").ok().flatten().and_then(|n| n.get(4..)),
            _ => None,
        };
        let mut values = Boxes { rest: item };
        while let Ok(Some((part, data))) = values.next() {
            let (b"data", Some((_, value))) = (&part, data.split_first_chunk::<8>()) else {
                continue;
            };
            let text = String::from_utf8_lossy(value);
            if let Some(name) = free_name {
                push(&mut tags, &String::from_utf8_lossy(name), &text);
            } else if let Some((_, name)) = ITEMS.iter().find(|(item, _)| **item == kind) {
                push(&mut tags, name, &text);
            } else if let Some((_, name, _)) = COUNTS.iter().find(|(item, ..)| **item == kind) {
                match *value {
                    [_, _, a, b, c, d, ..] if [a, b] != [0, 0] => {
                        let (number, total) = (u16::from_be_bytes([a, b]), [c, d]);
                        let text = match u16::from_be_bytes(total) {
                            0 => number.to_string(),
                            total => format!("{number}/{total}"),
                        };
                        push(&mut tags, name, &text);
                    }
                    _ => {}
                }
            } else if let (b"gnre", &[a, b]) = (&kind, value) {
                // Counted from 1.
                let number = usize::from(u16::from_be_bytes([a, b]));
                let name = number.checked_sub(1).and_then(genre);
                push(&mut tags, "GENRE", name.unwrap_or(""));
            }
        }
    }
    tags
}

/// The `udta` box of `tags`, or nothing when there are none.
pub(crate) fn write(tags: &[(String, String)]) -> Vec<u8> {
    if tags.is_empty() {
        return Vec::new();
    }
    let data = |kind: u32, value: &[u8]| atom(b"data", &[&kind.to_be_bytes(), &[0; 4], value]);
    let mut list = Vec::new();
    for (item, name) in ITEMS {
        let values = tags.iter().filter(|(n, _)| n == name);
        let values: Vec<u8> = values.flat_map(|(_, v)| data(TEXT, v.as_bytes())).collect();
        if !values.is_empty() {
            list.extend(atom(item, &[&values]));
        }
    }
    let count = |name: &str, value: &str| {
        let (item, _, len) = COUNTS.into_iter().find(|(_, n, _)| *n == name)?;
        let (number, total) = value.split_once('/').unwrap_or((value, "0"));
        let number: u16 = number.trim().parse().ok().filter(|&n| n > 0)?;
        let total: u16 = total.trim().parse().ok()?;
        let mut numbers = [[0; 2], number.to_be_bytes(), total.to_be_bytes()].concat();
        numbers.resize(len, 0);
        Some(atom(item, &[&data(NUMBERS, &numbers)]))
    };
    for (name, value) in tags {
        if ITEMS.iter().any(|(_, item)| item == name) {
            continue;
        }
        list.extend(count(name, value).unwrap_or_else(|| {
            let domain = atom(b"mean", &[&[0; 4], b"com.apple.iTunes"]);
            let name = atom(b"name", &[&[0; 4], name.as_bytes()]);
            atom(b"----", &[&domain, &name, &data(TEXT, value.as_bytes())])
        }));
    }
    let handler = atom(b"hdlr", &[&[0; 8], b"mdirappl", &[0; 9]]);
    let meta = atom(b"meta", &[&[0; 4], &handler, &atom(b"ilst", &[&list])]);
    atom(b"udta", &[&meta])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(list: &[(&str, &str)]) -> Vec<(String, String)> {
        let owned = |&(name, value): &(&str, &str)| (name.to_string(), value.to_string());
        list.iter().map(owned).collect()
    }

    #[test]
    fn tags_come_back() {
        let song = tags(&[
            ("TITLE", "Canção"),
            ("ARTIST", "Ana"),
            ("ARTIST", "Bia"),
            ("TRACKNUMBER", "3/12"),
            ("DISCNUMBER", "1"),
            ("MOOD", "calm"),
        ]);
        let file = atom(b"moov", &[&write(&song)]);
        assert_eq!(read(&file), song);
        for len in 0..file.len() {
            assert!(song.starts_with(&read(&file[..len])), "{len}");
        }
        assert_eq!(write(&[]), []);
    }

    #[test]
    fn a_track_that_is_no_number_keeps_its_text() {
        let song = tags(&[("TRACKNUMBER", "A1"), ("DISCNUMBER", "70000")]);
        assert_eq!(read(&atom(b"moov", &[&write(&song)])), song);
    }

    #[test]
    fn a_genre_by_number() {
        let value = atom(b"data", &[&[0; 8], &[0, 18]]);
        let list = atom(b"ilst", &[&atom(b"gnre", &[&value])]);
        let file = atom(
            b"moov",
            &[&atom(b"udta", &[&atom(b"meta", &[&[0; 4], &list])])],
        );
        assert_eq!(read(&file), tags(&[("GENRE", "Rock")]));
    }
}
