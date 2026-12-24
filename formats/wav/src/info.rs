//! The tags of a WAV file: the `LIST` chunk of type `INFO`.

use primateria_core::{tags, text};

/// What `INFO` has a place for. ffmpeg writes the track as `IPRT`, others as `ITRK`.
const ITEMS: [(&[u8; 4], &str); 9] = [
    (b"INAM", "TITLE"),
    (b"IART", "ARTIST"),
    (b"IPRD", "ALBUM"),
    (b"ITRK", "TRACKNUMBER"),
    (b"IPRT", "TRACKNUMBER"),
    (b"ICRD", "DATE"),
    (b"IGNR", "GENRE"),
    (b"ICMT", "COMMENT"),
    (b"ICOP", "COPYRIGHT"),
];

/// The chunks of `bytes`, up to one that is cut short or has no size.
fn chunks(mut bytes: &[u8]) -> impl Iterator<Item = (&[u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let (id, rest) = bytes.split_first_chunk::<4>()?;
        let (size, rest) = rest.split_first_chunk()?;
        let size = u32::from_le_bytes(*size) as usize;
        let body = rest.get(..size).filter(|_| size > 0)?;
        bytes = rest.get(size + (size & 1)..).unwrap_or_default();
        Some((id, body))
    })
}

/// The tags of the file, before or after its samples.
pub(crate) fn read(input: &[u8]) -> Vec<(String, String)> {
    let mut info = Vec::new();
    let mut id3 = Vec::new();
    for (id, body) in chunks(input.get(12..).unwrap_or_default()) {
        match (id, body.strip_prefix(b"INFO")) {
            (b"LIST", Some(list)) => {
                for (id, value) in chunks(list) {
                    let item = ITEMS.iter().find(|(item, _)| *item == id);
                    let value = value.split(|&b| b == 0).next().unwrap_or_default();
                    let value = text::decode_text_or_windows_1252(value);
                    if let (Some((_, name)), Ok(value)) = (item, value) {
                        tags::push(&mut info, name, &value);
                    }
                }
            }
            (b"id3 " | b"ID3 ", _) => id3 = tags::from_id3v2(body),
            _ => {}
        }
    }
    if info.is_empty() {
        return id3;
    }
    info
}

/// The `LIST` chunk of the tags that have a place there, or nothing when none has.
pub(crate) fn write(tags: &[(String, String)]) -> Vec<u8> {
    let mut list = Vec::new();
    for (name, value) in tags {
        let Some((id, _)) = ITEMS.iter().find(|(_, item)| item == name) else {
            continue;
        };
        list.extend(*id);
        // A zero ends the text, and another makes its length even.
        list.extend((value.len() as u32 + 1).to_le_bytes());
        list.extend(value.as_bytes());
        list.resize((list.len() + 1).next_multiple_of(2), 0);
    }
    if list.is_empty() {
        return list;
    }
    let size = (4 + list.len() as u32).to_le_bytes();
    [b"LIST", &size[..], b"INFO", &list].concat()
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
        let song = tags(&[("TITLE", "Canção"), ("ARTIST", "Ana"), ("TRACKNUMBER", "3")]);
        let list = write(&song);
        assert_eq!(list.len() % 2, 0);
        // After the samples too, and past a chunk nobody knows.
        let file = [
            &b"RIFF\0\0\0\0WAVEdata\x01\0\0\0x\0junk\x02\0\0\0xx"[..],
            &list,
        ]
        .concat();
        assert_eq!(read(&file), song);
        for len in 0..file.len() {
            assert!(song.starts_with(&read(&file[..len])), "{len}");
        }
    }

    #[test]
    fn a_tag_without_a_place_is_left_out() {
        assert_eq!(write(&tags(&[("MOOD", "calm")])), []);
        assert_eq!(write(&[]), []);
    }

    #[test]
    fn text_that_is_not_utf8_is_windows_1252() {
        let file = b"RIFF\0\0\0\0WAVELIST\x10\0\0\0INFOINAM\x04\0\0\0Ol\xE1\0";
        assert_eq!(read(file), tags(&[("TITLE", "Olá")]));
    }
}
