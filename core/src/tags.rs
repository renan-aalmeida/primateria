//! The text tags of audio files: Vorbis comments, as FLAC, Vorbis and Opus files hold
//! them, and ID3, as MP3 and AIFF files do.
//!
//! A tag is a name and a value. The names are those of Vorbis comments in capitals, such
//! as `TITLE`, `ARTIST`, `ALBUM`, `ALBUMARTIST`, `TRACKNUMBER` (`3` or `3/12`), `DATE` and
//! `GENRE`; a name may repeat. Reading never fails: a damaged tag gives what comes before
//! the damage, since the sound does not depend on it.

use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::text::decode_windows_1252;

/// Tags kept of one file. A small file could hold any number of empty ones.
const MAX_TAGS: usize = 1 << 16;

/// What a FLAC metadata block holds, 24 bits of length.
const MAX_VORBIS: usize = (1 << 24) - 1;

/// What the length of an ID3v2 tag holds, 28 bits.
const MAX_ID3V2: usize = (1 << 28) - 1;

/// Names that tell of the file they were in and not of the music: true no more once the
/// sound is in another one. Pictures are not text.
const OF_THE_FILE: [&str; 9] = [
    "ENCODER",
    "ITUNSMPB",
    "ITUNNORM",
    "R128_TRACK_GAIN",
    "R128_ALBUM_GAIN",
    "WAVEFORMATEXTENSIBLE_CHANNEL_MASK",
    "METADATA_BLOCK_PICTURE",
    "COVERART",
    "COVERARTMIME",
];

/// ID3's text frames: the name in ID3v2.2, in 2.3 and 2.4, and the tag's.
const FRAMES: [(&[u8], &[u8; 4], &str); 17] = [
    (b"TT2", b"TIT2", "TITLE"),
    (b"TP1", b"TPE1", "ARTIST"),
    (b"TAL", b"TALB", "ALBUM"),
    (b"TP2", b"TPE2", "ALBUMARTIST"),
    (b"TRK", b"TRCK", "TRACKNUMBER"),
    (b"TPA", b"TPOS", "DISCNUMBER"),
    (b"TYE", b"TDRC", "DATE"),
    (b"TCO", b"TCON", "GENRE"),
    (b"TCM", b"TCOM", "COMPOSER"),
    (b"TXT", b"TEXT", "LYRICIST"),
    (b"TP3", b"TPE3", "CONDUCTOR"),
    (b"TP4", b"TPE4", "REMIXER"),
    (b"TPB", b"TPUB", "PUBLISHER"),
    (b"TCR", b"TCOP", "COPYRIGHT"),
    (b"TRC", b"TSRC", "ISRC"),
    (b"TBP", b"TBPM", "BPM"),
    (b"TT1", b"TIT1", "GROUPING"),
];

/// ID3v1's genres and Winamp's additions, by number.
const GENRES: [&str; 148] = [
    "Blues",
    "Classic Rock",
    "Country",
    "Dance",
    "Disco",
    "Funk",
    "Grunge",
    "Hip-Hop",
    "Jazz",
    "Metal",
    "New Age",
    "Oldies",
    "Other",
    "Pop",
    "R&B",
    "Rap",
    "Reggae",
    "Rock",
    "Techno",
    "Industrial",
    "Alternative",
    "Ska",
    "Death Metal",
    "Pranks",
    "Soundtrack",
    "Euro-Techno",
    "Ambient",
    "Trip-Hop",
    "Vocal",
    "Jazz+Funk",
    "Fusion",
    "Trance",
    "Classical",
    "Instrumental",
    "Acid",
    "House",
    "Game",
    "Sound Clip",
    "Gospel",
    "Noise",
    "AlternRock",
    "Bass",
    "Soul",
    "Punk",
    "Space",
    "Meditative",
    "Instrumental Pop",
    "Instrumental Rock",
    "Ethnic",
    "Gothic",
    "Darkwave",
    "Techno-Industrial",
    "Electronic",
    "Pop-Folk",
    "Eurodance",
    "Dream",
    "Southern Rock",
    "Comedy",
    "Cult",
    "Gangsta",
    "Top 40",
    "Christian Rap",
    "Pop/Funk",
    "Jungle",
    "Native American",
    "Cabaret",
    "New Wave",
    "Psychadelic",
    "Rave",
    "Showtunes",
    "Trailer",
    "Lo-Fi",
    "Tribal",
    "Acid Punk",
    "Acid Jazz",
    "Polka",
    "Retro",
    "Musical",
    "Rock & Roll",
    "Hard Rock",
    "Folk",
    "Folk-Rock",
    "National Folk",
    "Swing",
    "Fast Fusion",
    "Bebob",
    "Latin",
    "Revival",
    "Celtic",
    "Bluegrass",
    "Avantgarde",
    "Gothic Rock",
    "Progressive Rock",
    "Psychedelic Rock",
    "Symphonic Rock",
    "Slow Rock",
    "Big Band",
    "Chorus",
    "Easy Listening",
    "Acoustic",
    "Humour",
    "Speech",
    "Chanson",
    "Opera",
    "Chamber Music",
    "Sonata",
    "Symphony",
    "Booty Bass",
    "Primus",
    "Porn Groove",
    "Satire",
    "Slow Jam",
    "Club",
    "Tango",
    "Samba",
    "Folklore",
    "Ballad",
    "Power Ballad",
    "Rhythmic Soul",
    "Freestyle",
    "Duet",
    "Punk Rock",
    "Drum Solo",
    "A capella",
    "Euro-House",
    "Dance Hall",
    "Goa",
    "Drum & Bass",
    "Club-House",
    "Hardcore",
    "Terror",
    "Indie",
    "BritPop",
    "Negerpunk",
    "Polsk Punk",
    "Beat",
    "Christian Gangsta",
    "Heavy Metal",
    "Black Metal",
    "Crossover",
    "Contemporary Christian",
    "Christian Rock",
    "Merengue",
    "Salsa",
    "Thrash Metal",
    "Anime",
    "JPop",
    "SynthPop",
];

/// The genre that ID3v1 and MP4 files give by `number`, from 0.
pub fn genre(number: usize) -> Option<&'static str> {
    GENRES.get(number).copied()
}

/// Adds a tag: `name` in capitals, `value` without the spaces and zeros around it. Left
/// out are empty values and what tells of the file and not of the music, such as the
/// encoder's name.
pub fn push(tags: &mut Vec<(String, String)>, name: &str, value: &str) {
    let name = name.trim().to_uppercase();
    let value = value.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    let is_kept = !name.is_empty() && !value.is_empty() && !OF_THE_FILE.contains(&&name[..]);
    if is_kept && tags.len() < MAX_TAGS {
        tags.push((name, value.to_string()));
    }
}

/// The tags of a Vorbis comment block, from its vendor string on.
pub fn from_vorbis(block: &[u8]) -> Vec<(String, String)> {
    let mut tags = Vec::new();
    let mut rest = block;
    let Some(_vendor) = field(&mut rest) else {
        return tags;
    };
    let Some((count, after)) = rest.split_first_chunk() else {
        return tags;
    };
    rest = after;
    for _ in 0..u32::from_le_bytes(*count) {
        let Some(comment) = field(&mut rest) else {
            break;
        };
        let comment = String::from_utf8_lossy(comment);
        if let Some((name, value)) = comment.split_once('=') {
            // Xiph's own name for it, which ffmpeg writes too.
            let is_comment = name.eq_ignore_ascii_case("DESCRIPTION");
            push(&mut tags, if is_comment { "COMMENT" } else { name }, value);
        }
    }
    tags
}

/// The bytes after a length of 32 bits.
fn field<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (len, after) = rest.split_first_chunk()?;
    let (field, after) = after.split_at_checked(u32::from_le_bytes(*len) as usize)?;
    *rest = after;
    Some(field)
}

/// A Vorbis comment block of `tags`, without the last bit that Vorbis itself adds. A name
/// that the format does not allow, and what goes past the 16 MB of a FLAC block, is left
/// out.
pub fn to_vorbis(tags: &[(String, String)]) -> Vec<u8> {
    let vendor = b"primateria";
    let mut out = Vec::new();
    out.extend((vendor.len() as u32).to_le_bytes());
    out.extend(vendor);
    let count_at = out.len();
    out.extend([0; 4]);
    let mut count = 0u32;
    for (name, value) in tags {
        let is_name = name.bytes().all(|b| matches!(b, 0x20..=0x7D) && b != b'=');
        let len = name.len() + 1 + value.len();
        if is_name && !name.is_empty() && out.len() + 4 + len <= MAX_VORBIS {
            out.extend((len as u32).to_le_bytes());
            out.extend([name.as_bytes(), b"=", value.as_bytes()].concat());
            count += 1;
        }
    }
    out[count_at..count_at + 4].copy_from_slice(&count.to_le_bytes());
    out
}

/// The tags of the ID3v2 tag that `data` starts with, of version 2.2, 2.3 or 2.4.
/// Comments and lyrics that have a description of their own are left out, as programs
/// keep their settings there.
pub fn from_id3v2(data: &[u8]) -> Vec<(String, String)> {
    let mut tags = Vec::new();
    let Some((&[b'I', b'D', b'3', version @ 2..=4, _, flags, size @ ..], body)) =
        data.split_first_chunk::<10>()
    else {
        return tags;
    };
    let body = &body[..syncsafe(size).min(body.len())];
    let is_padded = flags & 0x80 != 0;
    let whole = match is_padded && version < 4 {
        true => unpadded(body),
        false => Cow::Borrowed(body),
    };
    let mut rest = &whole[..];
    if flags & 0x40 != 0 {
        // Version 2.2 has compression here, of a kind never defined.
        let extended = match (version, rest.first_chunk()) {
            (3, Some(&size)) => 4 + u32::from_be_bytes(size) as usize,
            (4, Some(&size)) => syncsafe(size),
            _ => return tags,
        };
        rest = rest.get(extended..).unwrap_or_default();
    }
    while let Some((name, flags, frame)) = next_frame(&mut rest, version) {
        // Compressed or encrypted.
        let (closed, grouped) = match version {
            4 => (0x0C, 0x40),
            _ => (0xC0, 0x20),
        };
        if flags & closed != 0 {
            continue;
        }
        let mut skipped = usize::from(flags & grouped != 0);
        if version == 4 && flags & 1 != 0 {
            skipped += 4;
        }
        let frame = frame.get(skipped..).unwrap_or_default();
        let frame = match version == 4 && (is_padded || flags & 2 != 0) {
            true => unpadded(frame),
            false => Cow::Borrowed(frame),
        };
        read_frame(name, &frame, &mut tags);
    }
    tags
}

fn syncsafe(bytes: [u8; 4]) -> usize {
    let push = |size, b| size << 7 | usize::from(b & 0x7F);
    bytes.into_iter().fold(0, push)
}

/// Without the zeros that keep a tag's bytes from looking like the start of sound.
fn unpadded(bytes: &[u8]) -> Cow<'_, [u8]> {
    if !bytes.windows(2).any(|pair| pair == [0xFF, 0]) {
        return Cow::Borrowed(bytes);
    }
    let mut last = 0;
    let kept = bytes.iter().copied().filter(|&b| {
        let is_padding = last == 0xFF && b == 0;
        last = b;
        !is_padding
    });
    Cow::Owned(kept.collect())
}

/// Takes the first frame off `rest`: its name, format flags and content. `None` at the
/// padding that ends a tag.
fn next_frame<'a>(rest: &mut &'a [u8], version: u8) -> Option<(&'a [u8], u8, &'a [u8])> {
    let name_len = if version == 2 { 3 } else { 4 };
    let name = rest.get(..name_len).filter(|name| name[0] != 0)?;
    let (size, flags, after) = match version {
        2 => {
            let (&[a, b, c], after) = rest[name_len..].split_first_chunk()?;
            (u32::from_be_bytes([0, a, b, c]) as usize, 0, after)
        }
        _ => {
            let (&[a, b, c, d, _, flags], after) = rest[name_len..].split_first_chunk()?;
            let size = match version {
                3 => u32::from_be_bytes([a, b, c, d]) as usize,
                _ => syncsafe([a, b, c, d]),
            };
            (size, flags, after)
        }
    };
    let (frame, after) = after.split_at_checked(size)?;
    *rest = after;
    Some((name, flags, frame))
}

fn read_frame(name: &[u8], frame: &[u8], tags: &mut Vec<(String, String)>) {
    let Some((&encoding, text)) = frame.split_first() else {
        return;
    };
    match name {
        b"TXX" | b"TXXX" => {
            let (description, text) = described(encoding, text);
            let mut name = String::new();
            each_string(encoding, description, |s| name = s);
            each_string(encoding, text, |value| push(tags, &name, &value));
        }
        b"COM" | b"COMM" | b"ULT" | b"USLT" => {
            // Three letters of the language come first.
            let (description, text) = described(encoding, text.get(3..).unwrap_or_default());
            let mut is_named = false;
            each_string(encoding, description, |s| is_named |= !s.is_empty());
            let name = match name.starts_with(b"C") {
                true => "COMMENT",
                false => "LYRICS",
            };
            if !is_named {
                each_string(encoding, text, |value| push(tags, name, &value));
            }
        }
        _ => {
            let known = FRAMES.iter().find(|(old, new, _)| {
                // The year's own frame, before version 2.4.
                name == *old || name == *new || name == b"TYER" && *new == b"TDRC"
            });
            if let Some((_, _, tag)) = known {
                each_string(encoding, text, |value| match *tag {
                    "GENRE" => push(tags, tag, &genre_name(&value)),
                    _ => push(tags, tag, &value),
                });
            }
        }
    }
}

/// ID3 may give a genre by number, `17` or `(17)`, or by both, `(17)Rock`.
fn genre_name(value: &str) -> Cow<'_, str> {
    let (number, name) = match value.strip_prefix('(').and_then(|v| v.split_once(')')) {
        Some((number, name)) => (number, name),
        None => (value, ""),
    };
    match number.trim().parse().ok().and_then(genre) {
        Some(_) if !name.is_empty() => Cow::Borrowed(name),
        Some(genre) => Cow::Borrowed(genre),
        None => Cow::Borrowed(value),
    }
}

/// A description and the text after the zero that ends it.
fn described(encoding: u8, bytes: &[u8]) -> (&[u8], &[u8]) {
    let (at, len) = match encoding {
        1 | 2 => {
            let units = bytes.as_chunks::<2>().0;
            (units.iter().position(|u| *u == [0, 0]).map(|at| at * 2), 2)
        }
        _ => (bytes.iter().position(|&b| b == 0), 1),
    };
    match at {
        Some(at) => (&bytes[..at], &bytes[at + len..]),
        None => (&[], bytes),
    }
}

/// Calls `each` with the strings of `bytes`, which zeros separate.
fn each_string(encoding: u8, bytes: &[u8], mut each: impl FnMut(String)) {
    match encoding {
        1 | 2 => {
            let mut is_little = encoding == 1;
            for mut units in bytes.as_chunks::<2>().0.split(|u| *u == [0, 0]) {
                if let Some(([0xFF, 0xFE] | [0xFE, 0xFF], after)) = units.split_first() {
                    is_little = units[0] == [0xFF, 0xFE];
                    units = after;
                }
                let units = units.iter().map(|&u| match is_little {
                    true => u16::from_le_bytes(u),
                    false => u16::from_be_bytes(u),
                });
                let chars = char::decode_utf16(units);
                each(
                    chars
                        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                        .collect(),
                );
            }
        }
        3 => bytes
            .split(|&b| b == 0)
            .for_each(|s| each(String::from_utf8_lossy(s).into_owned())),
        // Latin-1 by the book, and what Windows calls that in practice.
        _ => bytes
            .split(|&b| b == 0)
            .for_each(|s| each(decode_windows_1252(s))),
    }
}

/// The tags of an ID3v1 tag: the 128 bytes at the end of an MP3 file, from `TAG` on.
pub fn from_id3v1(tag: &[u8; 128]) -> Vec<(String, String)> {
    let mut tags = Vec::new();
    if !tag.starts_with(b"TAG") {
        return tags;
    }
    let text = |field: &[u8]| {
        let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
        decode_windows_1252(&field[..end])
    };
    push(&mut tags, "TITLE", &text(&tag[3..33]));
    push(&mut tags, "ARTIST", &text(&tag[33..63]));
    push(&mut tags, "ALBUM", &text(&tag[63..93]));
    push(&mut tags, "DATE", &text(&tag[93..97]));
    push(&mut tags, "COMMENT", &text(&tag[97..127]));
    // Version 1.1 puts the track after a comment's zero.
    if tag[125] == 0 && tag[126] != 0 {
        push(&mut tags, "TRACKNUMBER", &tag[126].to_string());
    }
    push(&mut tags, "GENRE", genre(tag[127].into()).unwrap_or(""));
    tags
}

/// An ID3v2.4 tag of `tags`, or nothing when there are none. What goes past the 256 MB
/// that such a tag holds is left out.
pub fn to_id3v2(tags: &[(String, String)]) -> Vec<u8> {
    let mut values: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (name, value) in tags {
        values.entry(name).or_default().push(value);
    }
    let mut frames = Vec::new();
    let mut frame = |name: &[u8; 4], head: &[&[u8]], values: Vec<&str>| {
        // 3 is UTF-8. Zeros separate the values.
        let content = [&[3], &head.concat()[..], values.join("\0").as_bytes()].concat();
        if frames.len() + 10 + content.len() <= MAX_ID3V2 {
            frames.extend(name);
            frames.extend(to_syncsafe(content.len()));
            frames.extend([0; 2]);
            frames.extend(content);
        }
    };
    for (_, name, tag) in FRAMES {
        if let Some(values) = values.remove(tag) {
            frame(name, &[], values);
        }
    }
    // No language, and no description.
    for (name, tag) in [(b"COMM", "COMMENT"), (b"USLT", "LYRICS")] {
        if let Some(values) = values.remove(tag) {
            frame(name, &[b"XXX\0"], values);
        }
    }
    for (tag, values) in values {
        frame(b"TXXX", &[tag.as_bytes(), &[0]], values);
    }
    if frames.is_empty() {
        return frames;
    }
    [b"ID3\x04\0\0", &to_syncsafe(frames.len())[..], &frames].concat()
}

fn to_syncsafe(size: usize) -> [u8; 4] {
    [21, 14, 7, 0].map(|shift| (size >> shift) as u8 & 0x7F)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(list: &[(&str, &str)]) -> Vec<(String, String)> {
        let owned = |&(name, value): &(&str, &str)| (name.to_string(), value.to_string());
        list.iter().map(owned).collect()
    }

    /// An ID3v2 tag of `frames`, each a name, flags and content.
    fn id3(version: u8, flags: u8, frames: &[(&str, u8, &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for (name, flags, content) in frames {
            body.extend(name.as_bytes());
            let size = content.len() as u32;
            match version {
                2 => body.extend(&size.to_be_bytes()[1..]),
                3 => body.extend([&size.to_be_bytes()[..], &[0, *flags]].concat()),
                _ => body.extend([&to_syncsafe(content.len())[..], &[0, *flags]].concat()),
            }
            body.extend(*content);
        }
        // Padding.
        body.extend([0; 20]);
        [
            b"ID3",
            &[version, 0, flags],
            &to_syncsafe(body.len())[..],
            &body,
        ]
        .concat()
    }

    const SONG: [(&str, &str); 9] = [
        ("TITLE", "Canção"),
        ("ARTIST", "Ana"),
        ("ARTIST", "Bia"),
        ("TRACKNUMBER", "3/12"),
        ("DATE", "2004-05-06"),
        ("GENRE", "Forró"),
        ("COMMENT", "one\ntwo"),
        ("LYRICS", "la la"),
        ("MOOD", "日本 🎵"),
    ];

    #[test]
    fn vorbis_and_id3_keep_every_tag() {
        let song = tags(&SONG);
        assert_eq!(from_vorbis(&to_vorbis(&song)), song);
        assert_eq!(from_id3v2(&to_id3v2(&song)), song);
        assert_eq!(to_id3v2(&[]), []);
    }

    #[test]
    fn names_are_capitals_and_what_tells_of_the_file_is_left_out() {
        let mut read = Vec::new();
        for (name, value) in [
            ("Title", " a \0"),
            ("encoder", "Lavf60"),
            ("iTunSMPB", " 00000000 00000840"),
            ("METADATA_BLOCK_PICTURE", "AAAA"),
            ("album", ""),
            ("", "x"),
        ] {
            push(&mut read, name, value);
        }
        assert_eq!(read, tags(&[("TITLE", "a")]));
    }

    #[test]
    fn vorbis_leaves_out_names_it_cannot_hold() {
        let song = tags(&[("A=B", "x"), ("É", "x"), ("", "x"), ("OK", "a=b")]);
        assert_eq!(from_vorbis(&to_vorbis(&song)), tags(&[("OK", "a=b")]));
    }

    #[test]
    fn id3_versions_and_encodings() {
        let title = tags(&[("TITLE", "Olá")]);
        let utf16 = b"\x01\xFF\xFEO\0l\0\xE1\0\0\0";
        assert_eq!(from_id3v2(&id3(2, 0, &[("TT2", 0, b"\0Ol\xE1\0")])), title);
        assert_eq!(from_id3v2(&id3(3, 0, &[("TIT2", 0, utf16)])), title);
        assert_eq!(
            from_id3v2(&id3(4, 0, &[("TIT2", 0, b"\x02\0O\0l\0\xE1")])),
            title
        );
        assert_eq!(
            from_id3v2(&id3(4, 0, &[("TIT2", 0, "\x03Olá".as_bytes())])),
            title
        );
        // Unknown versions and other data.
        assert_eq!(from_id3v2(&id3(5, 0, &[("TIT2", 0, b"\0a")])), []);
        assert_eq!(from_id3v2(b"RIFF"), []);
    }

    #[test]
    fn id3_frame_flags() {
        let a = tags(&[("TITLE", "a")]);
        // Padded against a false start of sound: the byte order mark, by frame or by tag.
        let padded = b"\x01\xFF\0\xFEa\0";
        assert_eq!(from_id3v2(&id3(4, 0, &[("TIT2", 2, padded)])), a);
        assert_eq!(from_id3v2(&id3(4, 0x80, &[("TIT2", 0, padded)])), a);
        // A group's number, and the length without padding.
        assert_eq!(
            from_id3v2(&id3(4, 0, &[("TIT2", 0x41, b"\x07\0\0\0\x02\0a")])),
            a
        );
        assert_eq!(from_id3v2(&id3(3, 0, &[("TIT2", 0x20, b"\x07\0a")])), a);
        // Compressed frames are skipped, and the one after is read.
        let frames: [(&str, u8, &[u8]); 2] = [("TALB", 0x80, b"\0\0\0\x02xx"), ("TIT2", 0, b"\0a")];
        assert_eq!(from_id3v2(&id3(3, 0, &frames)), a);
        // An extended header, whose size leaves itself out in 2.3 and not in 2.4.
        let frame = b"TIT2\0\0\0\x02\0\0\0a";
        let v3 = [b"ID3\x03\0\x40\0\0\0\x16\0\0\0\x06\0\0\0\0\0\0", &frame[..]].concat();
        let v4 = [b"ID3\x04\0\x40\0\0\0\x12\0\0\0\x06\x01\0", &frame[..]].concat();
        assert_eq!(from_id3v2(&v3), a);
        assert_eq!(from_id3v2(&v4), a);
    }

    #[test]
    fn id3_year_genres_comments_and_free_names() {
        let read = from_id3v2(&id3(
            3,
            0,
            &[
                ("TYER", 0, b"\x001999"),
                ("TCON", 0, b"\0(17)"),
                ("TCON", 0, b"\x0052"),
                ("TCON", 0, b"\0(4)Eurodisco"),
                ("TCON", 0, b"\0Samba"),
                ("COMM", 0, b"\0engiTunNORM\0 000003E8"),
                ("COMM", 0, b"\0eng\0nice"),
                ("TXXX", 0, b"\0Mood\0calm"),
                ("PRIV", 0, b"\0secret"),
            ],
        ));
        let expected = [
            ("DATE", "1999"),
            ("GENRE", "Rock"),
            ("GENRE", "Electronic"),
            ("GENRE", "Eurodisco"),
            ("GENRE", "Samba"),
            ("COMMENT", "nice"),
            ("MOOD", "calm"),
        ];
        assert_eq!(read, tags(&expected));
    }

    #[test]
    fn id3v1_fields() {
        let mut tag = [0; 128];
        tag[..3].copy_from_slice(b"TAG");
        tag[3..6].copy_from_slice(b"Ol\xE1");
        tag[33..36].copy_from_slice(b"Ana");
        tag[93..97].copy_from_slice(b"1987");
        tag[126] = 7;
        tag[127] = 17;
        let expected = [
            ("TITLE", "Olá"),
            ("ARTIST", "Ana"),
            ("DATE", "1987"),
            ("TRACKNUMBER", "7"),
            ("GENRE", "Rock"),
        ];
        assert_eq!(from_id3v1(&tag), tags(&expected));
        assert_eq!(from_id3v1(&[0; 128]), []);
    }

    #[test]
    fn damaged_tags_give_what_comes_before_the_damage() {
        let song = tags(&SONG);
        for whole in [to_vorbis(&song), to_id3v2(&song)] {
            for len in 0..whole.len() {
                let read = match whole.starts_with(b"ID3") {
                    true => from_id3v2(&whole[..len]),
                    false => from_vorbis(&whole[..len]),
                };
                assert!(song.starts_with(&read), "{len}: {read:?}");
            }
        }
        // A count and a length that the block does not have.
        assert_eq!(from_vorbis(&[0, 0, 0, 0, 255, 255, 255, 255]), []);
        assert_eq!(from_vorbis(&[255; 12]), []);
    }

    #[test]
    fn a_small_file_does_not_make_any_number_of_tags() {
        let content = [&[3][..], &b"a\0".repeat(MAX_TAGS + 10)].concat();
        assert_eq!(
            from_id3v2(&id3(4, 0, &[("TIT2", 0, &content)])).len(),
            MAX_TAGS
        );
    }
}
