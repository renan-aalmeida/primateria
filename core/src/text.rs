//! Text input for the text formats: UTF-8, or UTF-16 when a byte order mark
//! says so. Excel's "Unicode text" and many Windows tools write UTF-16LE with
//! a BOM; without a BOM the input is read as UTF-8.

use std::borrow::Cow;

use crate::Inline;

/// Which encoding the input claimed and broke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidText {
    /// Read as UTF-8, and not valid UTF-8.
    Utf8,
    /// A UTF-16 byte order mark, followed by invalid UTF-16.
    Utf16,
}

/// The input as text, without its byte order mark.
///
/// `FF FE` starts UTF-16LE and `FE FF` UTF-16BE: those are converted to UTF-8.
/// Anything else is UTF-8, with an `EF BB BF` mark skipped and the bytes
/// borrowed. `Err` names the encoding whose rules the bytes break: an odd
/// UTF-16 length or a lone surrogate, or invalid UTF-8.
pub fn decode_text(input: &[u8]) -> Result<Cow<'_, str>, InvalidText> {
    decode(input, false)
}

/// Like [`decode_text`] on the first `max` bytes, for probes: a character
/// that the cut at `max` splits is dropped instead of being invalid. `None`
/// when the bytes before the cut are invalid.
pub fn decode_text_head(input: &[u8], max: usize) -> Option<Cow<'_, str>> {
    decode(&input[..input.len().min(max)], input.len() > max).ok()
}

/// Windows-1252 bytes as text, which is how browsers read a page that is
/// not UTF-8 and names no charset. 0x81, 0x8D, 0x8F, 0x90 and 0x9D, unassigned,
/// become the C1 controls of the same value, as in the WHATWG encoding standard.
pub fn decode_windows_1252(bytes: &[u8]) -> String {
    const HIGH: [char; 32] = [
        '\u{20AC}', '\u{81}', '\u{201A}', '\u{192}', '\u{201E}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{2C6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8D}', '\u{17D}',
        '\u{8F}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}',
        '\u{2014}', '\u{2DC}', '\u{2122}', '\u{161}', '\u{203A}', '\u{153}', '\u{9D}', '\u{17E}',
        '\u{178}',
    ];
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9F => HIGH[usize::from(b - 0x80)],
            _ => char::from(b),
        })
        .collect()
}

/// Like [`decode_text`], but bytes that are not UTF-8 are read as
/// [`decode_windows_1252`] when no non-ASCII character comes before the first
/// invalid byte. A UTF-8 BOM or character and then an invalid byte is UTF-8
/// that was cut or damaged, and stays `Err(InvalidText::Utf8)`: reading it as
/// Windows-1252 would garble every accent before the break.
pub fn decode_text_or_windows_1252(input: &[u8]) -> Result<Cow<'_, str>, InvalidText> {
    match decode_text(input) {
        Err(InvalidText::Utf8) => {
            let valid = std::str::from_utf8(input)
                .err()
                .map_or(0, |err| err.valid_up_to());
            if input[..valid].is_ascii() {
                Ok(Cow::Owned(decode_windows_1252(input)))
            } else {
                Err(InvalidText::Utf8)
            }
        }
        other => other,
    }
}

/// Bytes that are not UTF-8 as [`decode_windows_1252`] text, for the probes
/// of formats that fall back to it: `None` when a C0 control other than tab,
/// line feed, form feed or carriage return shows the bytes are binary.
pub fn windows_1252_text(bytes: &[u8]) -> Option<String> {
    bytes
        .iter()
        .all(|&b| b >= 0x20 || matches!(b, b'\t' | b'\n' | b'\r' | 0x0C))
        .then(|| decode_windows_1252(bytes))
}

fn decode(bytes: &[u8], cut: bool) -> Result<Cow<'_, str>, InvalidText> {
    if let Some(body) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(body, u16::from_le_bytes, cut).map(Cow::Owned);
    }
    if let Some(body) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(body, u16::from_be_bytes, cut).map(Cow::Owned);
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(Cow::Borrowed(text)),
        Err(err) if cut && err.error_len().is_none() => {
            std::str::from_utf8(&bytes[..err.valid_up_to()])
                .map(Cow::Borrowed)
                .map_err(|_| InvalidText::Utf8)
        }
        Err(_) => Err(InvalidText::Utf8),
    }
}

fn utf16(body: &[u8], unit: fn([u8; 2]) -> u16, cut: bool) -> Result<String, InvalidText> {
    let even = body.len() & !1;
    if even != body.len() && !cut {
        return Err(InvalidText::Utf16);
    }
    let mut units: Vec<u16> = body[..even]
        .chunks_exact(2)
        .map(|pair| unit([pair[0], pair[1]]))
        .collect();
    // A high surrogate whose partner the cut dropped.
    if cut && units.last().is_some_and(|u| (0xD800..0xDC00).contains(u)) {
        units.pop();
    }
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .map_err(|_| InvalidText::Utf16)
}

/// The text of `content`, a newline for each line break. A link or a picture has its
/// address after its text, as `text <url>`, but for a picture held in the document itself.
pub fn plain(content: &[Inline]) -> String {
    let mut out = String::new();
    for inline in content {
        match inline {
            Inline::Text(text) | Inline::Code(text) => out.push_str(text),
            Inline::Emphasis(inner) | Inline::Strong(inner) => out.push_str(&plain(inner)),
            Inline::Link { url, content, .. } => with_url(&mut out, &plain(content), url),
            // A picture itself, not where one is.
            Inline::Image { url, alt, .. } if url.starts_with("data:") => {
                out.push_str(&plain(alt));
            }
            Inline::Image { url, alt, .. } => with_url(&mut out, &plain(alt), url),
            Inline::SoftBreak | Inline::HardBreak => out.push('\n'),
        }
    }
    out
}

/// `text <url>`, or the one of them that says it all.
fn with_url(out: &mut String, text: &str, url: &str) {
    let bare = url.strip_prefix("mailto:").unwrap_or(url);
    if url.is_empty() || text == url || text == bare {
        out.push_str(text);
    } else if text.is_empty() {
        out.push_str(&format!("<{url}>"));
    } else {
        out.push_str(&format!("{text} <{url}>"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_1252_maps_the_high_bytes() {
        assert_eq!(
            decode_windows_1252(b"\xA9 Caf\xE9 \x80 \x93ok\x94 \x81"),
            "\u{A9} Caf\u{E9} \u{20AC} \u{201C}ok\u{201D} \u{81}"
        );
    }

    #[test]
    fn windows_1252_text_refuses_binary() {
        assert_eq!(
            windows_1252_text(b"Jo\xE3o;1\r\n\t\x0C").as_deref(),
            Some("Jo\u{E3}o;1\r\n\t\x0C")
        );
        assert_eq!(windows_1252_text(b"PK\x03\x04"), None);
        assert_eq!(windows_1252_text(b"a\0b"), None);
    }

    #[test]
    fn windows_1252_only_when_utf8_never_started() {
        assert_eq!(decode_text_or_windows_1252(b"S\xE3o").unwrap(), "S\u{E3}o");
        assert_eq!(
            decode_text_or_windows_1252("São".as_bytes()).unwrap(),
            "São"
        );
        // Cut inside a character, or damaged, after a good one: broken UTF-8.
        assert_eq!(
            decode_text_or_windows_1252(b"S\xC3\xA3o J\xC3"),
            Err(InvalidText::Utf8)
        );
        assert_eq!(
            decode_text_or_windows_1252(b"\xEF\xBB\xBFS\xE3o"),
            Err(InvalidText::Utf8)
        );
    }

    fn le(text: &str) -> Vec<u8> {
        let mut out = vec![0xFF, 0xFE];
        out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        out
    }

    fn be(text: &str) -> Vec<u8> {
        let mut out = vec![0xFE, 0xFF];
        out.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        out
    }

    #[test]
    fn utf8_is_borrowed_without_its_bom() {
        assert!(matches!(decode_text(b"a,b"), Ok(Cow::Borrowed("a,b"))));
        assert!(matches!(
            decode_text("\u{feff}é".as_bytes()),
            Ok(Cow::Borrowed("é"))
        ));
        assert_eq!(decode_text(b""), Ok(Cow::Borrowed("")));
    }

    #[test]
    fn utf16_with_a_bom_becomes_utf8() {
        let text = "nome\tvalor\r\nJoão\t😀\r\n";
        assert_eq!(decode_text(&le(text)).unwrap(), text);
        assert_eq!(decode_text(&be(text)).unwrap(), text);
        assert_eq!(decode_text(&[0xFF, 0xFE]).unwrap(), "");
    }

    #[test]
    fn broken_input_names_its_encoding() {
        assert_eq!(decode_text(b"\xFF\xFEa"), Err(InvalidText::Utf16));
        // A lone high surrogate, then a lone low one.
        assert_eq!(
            decode_text(&[0xFF, 0xFE, 0x3D, 0xD8]),
            Err(InvalidText::Utf16)
        );
        assert_eq!(
            decode_text(&[0xFE, 0xFF, 0xDE, 0x00]),
            Err(InvalidText::Utf16)
        );
        assert_eq!(decode_text(b"a\xFFb"), Err(InvalidText::Utf8));
        assert_eq!(decode_text(b"a\xC3"), Err(InvalidText::Utf8));
    }

    #[test]
    fn the_head_drops_a_character_the_cut_splits() {
        assert_eq!(decode_text_head("aé".as_bytes(), 2).unwrap(), "a");
        // Not at the cut: still invalid.
        assert_eq!(decode_text_head(b"a\xFFbc", 3), None);
        // The input ends there, so nothing was cut.
        assert_eq!(decode_text_head(b"a\xC3", 2), None);
        let emoji = le("a😀b");
        assert_eq!(decode_text_head(&emoji, 6).unwrap(), "a");
        assert_eq!(decode_text_head(&emoji, 5).unwrap(), "a");
        assert_eq!(decode_text_head(&emoji, 8).unwrap(), "a😀");
        assert_eq!(decode_text_head(&emoji, 100).unwrap(), "a😀b");
    }
}
