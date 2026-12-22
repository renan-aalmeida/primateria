//! Header lines, parts and the encodings that make them ASCII.

use std::borrow::Cow;

use primateria_core::text::decode_windows_1252;
use primateria_core::{Error, Result};

/// A message or one of its parts.
pub(crate) struct Part<'a> {
    /// Names in lower case; values as written, on one line.
    headers: Vec<(String, String)>,
    /// Whether the first line is a header.
    pub(crate) headers_first: bool,
    pub(crate) body: &'a [u8],
}

/// Names in lower case, and values without their quotes.
type Params = Vec<(String, String)>;

impl<'a> Part<'a> {
    pub(crate) fn parse(input: &'a [u8]) -> Part<'a> {
        let mut headers: Vec<(String, String)> = Vec::new();
        let mut rest = input;
        while !rest.is_empty() {
            let end = rest
                .iter()
                .position(|&b| b == b'\n')
                .map_or(rest.len(), |at| at + 1);
            let line = rest[..end].trim_ascii_end();
            if line.is_empty() {
                rest = &rest[end..];
                break;
            }
            // Headers are ASCII; some programs write UTF-8 or Windows-1252.
            let text = match std::str::from_utf8(line) {
                Ok(text) => Cow::Borrowed(text),
                Err(_) => Cow::Owned(decode_windows_1252(line)),
            };
            if let (true, Some((_, value))) = (text.starts_with([' ', '\t']), headers.last_mut()) {
                value.push_str(&text);
            } else {
                let name = text.split_once(':').filter(|(name, _)| {
                    !name.is_empty() && name.trim_end().bytes().all(|b| b.is_ascii_graphic())
                });
                let Some((name, value)) = name else {
                    break;
                };
                headers.push((
                    name.trim_end().to_ascii_lowercase(),
                    value.trim().to_owned(),
                ));
            }
            rest = &rest[end..];
        }
        Part {
            headers_first: !headers.is_empty(),
            headers,
            body: rest,
        }
    }

    /// A part of a digest is a message when it does not say what it is.
    pub(crate) fn default_to_message(&mut self) {
        if self.header("content-type").is_none() {
            let kind = ("content-type".to_owned(), "message/rfc822".to_owned());
            self.headers.push(kind);
        }
    }

    pub(crate) fn header(&self, name: &str) -> Option<String> {
        let found = self.headers.iter().find(|(n, _)| n == name);
        found.map(|(_, value)| value.clone())
    }

    /// `text/plain` when the part does not say.
    pub(crate) fn content_type(&self) -> (String, Params) {
        let (kind, params) = self.parameters("content-type");
        let known = kind.contains('/');
        (if known { kind } else { "text/plain".to_owned() }, params)
    }

    /// The value of a header up to its first `;`, in lower case, and what
    /// follows.
    pub(crate) fn parameters(&self, name: &str) -> (String, Params) {
        let value = self.header(name).unwrap_or_default();
        let mut quoted = false;
        let mut parts = value.split(|c| {
            quoted ^= c == '"';
            c == ';' && !quoted
        });
        let first = parts.next().unwrap_or("").trim().to_ascii_lowercase();
        let mut params = Params::new();
        // More than any program writes, and few enough to search by name.
        for part in parts.take(100) {
            if let Some((name, value)) = part.split_once('=') {
                let name = name.trim().to_ascii_lowercase();
                let value = value.trim();
                let inside = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'));
                let value = inside.unwrap_or(value).replace("\\\"", "\"");
                match name.split_once('*') {
                    // `filename*0*=UTF-8''a%20b`, in pieces or whole.
                    Some((name, _)) => {
                        let value = value.splitn(3, '\'').last().unwrap_or("");
                        let value = percent(value);
                        match params.iter_mut().find(|(n, _)| n == name) {
                            Some((_, all)) => all.push_str(&value),
                            None => params.push((name.to_owned(), value)),
                        }
                    }
                    None => params.push((name, value)),
                }
            }
        }
        (first, params)
    }

    /// The parts between lines of `--boundary`.
    pub(crate) fn split(&self, boundary: &str) -> Vec<Part<'a>> {
        let mark = format!("--{boundary}");
        let mut parts = Vec::new();
        let mut start = None;
        let mut at = 0;
        for line in self.body.split_inclusive(|&b| b == b'\n') {
            if let Some(after) = line.strip_prefix(mark.as_bytes()) {
                let last = after.starts_with(b"--");
                if last || after.trim_ascii().is_empty() {
                    if let Some(start) = start {
                        // The line break before the boundary belongs to it.
                        let part: &[u8] = &self.body[start..at];
                        let part = part.strip_suffix(b"\n").unwrap_or(part);
                        parts.push(Part::parse(part.strip_suffix(b"\r").unwrap_or(part)));
                    }
                    start = (!last).then_some(at + line.len());
                }
            }
            at += line.len();
        }
        // A message that was cut has no last boundary.
        if let Some(start) = start.filter(|&start| start < at) {
            parts.push(Part::parse(&self.body[start..]));
        }
        parts
    }

    /// The body without its transfer encoding.
    pub(crate) fn content(&self) -> Cow<'a, [u8]> {
        let encoding = self.header("content-transfer-encoding").unwrap_or_default();
        match &*encoding.trim().to_ascii_lowercase() {
            "base64" => Cow::Owned(base64(self.body)),
            "quoted-printable" => Cow::Owned(quoted_printable(self.body)),
            _ => Cow::Borrowed(self.body),
        }
    }
}

fn percent(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match hex_pair(bytes.get(at + 1..)) {
            Some(byte) if bytes[at] == b'%' => {
                out.push(byte);
                at += 3;
            }
            _ => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|bad| decode_windows_1252(bad.as_bytes()))
}

fn hex_pair(bytes: Option<&[u8]>) -> Option<u8> {
    let hex = |b: u8| char::from(b).to_digit(16);
    match bytes? {
        [h, l, ..] => Some((hex(*h)? * 16 + hex(*l)?) as u8),
        _ => None,
    }
}

/// What does not belong in base64 is skipped, as mail programs do.
fn base64(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for &byte in text {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    out
}

fn quoted_printable(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some((&byte, tail)) = rest.split_first() {
        rest = tail;
        if byte != b'=' {
            out.push(byte);
        } else if let Some(byte) = hex_pair(Some(tail)) {
            out.push(byte);
            rest = &tail[2..];
        } else {
            // A `=` at the end of a line joins it to the next.
            let end = tail.iter().position(|b| !matches!(b, b' ' | b'\t' | b'\r'));
            match end.map(|end| (tail[end], end)) {
                Some((b'\n', end)) => rest = &tail[end + 1..],
                None => rest = &[],
                Some(_) => out.push(byte),
            }
        }
    }
    out
}

/// Bytes in the character set a part names. Text that is not in the one it
/// names is read as Windows-1252.
pub(crate) fn charset_text(bytes: &[u8], name: &str) -> Result<String> {
    match &*name.trim().to_ascii_lowercase() {
        "" | "utf-8" | "utf8" | "us-ascii" | "ascii" => Ok(match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => decode_windows_1252(bytes),
        }),
        "iso-8859-1" | "latin1" | "windows-1252" | "cp1252" => Ok(decode_windows_1252(bytes)),
        "iso-8859-15" => {
            let latin9 = |&byte: &u8| match byte {
                0xA4 => '€',
                0xA6 => 'Š',
                0xA8 => 'š',
                0xB4 => 'Ž',
                0xB8 => 'ž',
                0xBC => 'Œ',
                0xBD => 'œ',
                0xBE => 'Ÿ',
                byte => char::from(byte),
            };
            Ok(bytes.iter().map(latin9).collect())
        }
        _ => Err(Error::UnsupportedFeature("eml: character set")),
    }
}

/// A header's text, its `=?utf-8?Q?ol=C3=A1?=` words decoded.
pub(crate) fn header_text(value: &str) -> Result<String> {
    let mut out = String::with_capacity(value.len());
    // A character may be cut between two words, so their bytes go together.
    let mut held: Option<(String, Vec<u8>)> = None;
    let mut rest = value;
    while !rest.is_empty() {
        let at = rest.find("=?").unwrap_or(rest.len());
        let (before, tail) = rest.split_at(at);
        let Some((charset, bytes, after)) = word(tail) else {
            // Not a word: this much is plain.
            let end = (at + 2).min(rest.len());
            flush(&mut held, &mut out)?;
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        };
        // White space between two words is not part of the text.
        if held.is_none() || !before.trim().is_empty() {
            flush(&mut held, &mut out)?;
            out.push_str(before);
        }
        match &mut held {
            Some((name, all)) if name.eq_ignore_ascii_case(charset) => all.extend(bytes),
            _ => {
                flush(&mut held, &mut out)?;
                held = Some((charset.to_owned(), bytes));
            }
        }
        rest = after;
    }
    flush(&mut held, &mut out)?;
    Ok(out.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn flush(held: &mut Option<(String, Vec<u8>)>, out: &mut String) -> Result<()> {
    if let Some((charset, bytes)) = held.take() {
        out.push_str(&charset_text(&bytes, &charset)?);
    }
    Ok(())
}

/// `=?charset?B?...?=` or `=?charset?Q?...?=` at the start of `text`.
fn word(text: &str) -> Option<(&str, Vec<u8>, &str)> {
    let (charset, rest) = text.strip_prefix("=?")?.split_once('?')?;
    let (kind, rest) = rest.split_once('?')?;
    // The standard's limit is 75 characters; some programs write more.
    let len = rest
        .as_bytes()
        .windows(2)
        .take(4096)
        .position(|end| end == b"?=")?;
    let (data, after) = (&rest[..len], &rest[len + 2..]);
    if data.contains([' ', '\t']) || charset.contains(' ') {
        return None;
    }
    let bytes = match kind {
        "B" | "b" => base64(data.as_bytes()),
        "Q" | "q" => quoted_printable(data.replace('_', " ").as_bytes()),
        _ => return None,
    };
    // A language may follow the character set.
    Some((charset.split('*').next().unwrap_or(charset), bytes, after))
}
