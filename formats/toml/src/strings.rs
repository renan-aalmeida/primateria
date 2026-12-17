//! TOML 1.0 strings: basic, literal, and their multi-line forms.
//!
//! Each reader takes the source and the index just past the opening quotes,
//! and returns the value and the index just past the closing quotes. The
//! source has CRLF already turned into LF, so a raw CR is a control character.

use primateria_core::{Error, Result};

/// The string of any kind starting at `src[at]`, a `"` or a `'`.
pub(crate) fn string(src: &str, at: usize) -> Result<(String, usize)> {
    let rest = &src.as_bytes()[at..];
    if rest.starts_with(b"\"\"\"") {
        multi_basic(src, at + 3)
    } else if rest.starts_with(b"'''") {
        multi_literal(src, at + 3)
    } else if rest.starts_with(b"\"") {
        basic(src, at + 1)
    } else {
        literal(src, at + 1)
    }
}

pub(crate) fn basic(src: &str, start: usize) -> Result<(String, usize)> {
    let bytes = src.as_bytes();
    let mut out = String::new();
    let (mut run, mut at) = (start, start);
    loop {
        match bytes.get(at) {
            None | Some(b'\n') => return Err(unterminated()),
            // Runs are cut at ASCII bytes only, so every slice is on a char boundary.
            Some(b'"') => {
                out.push_str(&src[run..at]);
                return Ok((out, at + 1));
            }
            Some(b'\\') => {
                out.push_str(&src[run..at]);
                at = escape(src, at + 1, &mut out)?;
                run = at;
            }
            Some(&b) if is_control(b) => return Err(control()),
            Some(_) => at += 1,
        }
    }
}

pub(crate) fn literal(src: &str, start: usize) -> Result<(String, usize)> {
    let bytes = src.as_bytes();
    let mut at = start;
    loop {
        match bytes.get(at) {
            None | Some(b'\n') => return Err(unterminated()),
            Some(b'\'') => return Ok((src[start..at].to_owned(), at + 1)),
            Some(&b) if is_control(b) => return Err(control()),
            Some(_) => at += 1,
        }
    }
}

/// A newline right after the opening quotes is trimmed; a `\` at the end of
/// a line trims all whitespace and newlines after it. One or two quotes just
/// before the closing three belong to the string.
fn multi_basic(src: &str, start: usize) -> Result<(String, usize)> {
    let bytes = src.as_bytes();
    let mut at = start + usize::from(bytes.get(start) == Some(&b'\n'));
    let mut out = String::new();
    let mut run = at;
    loop {
        match bytes.get(at) {
            None => return Err(unterminated()),
            Some(b'"') => {
                let quotes = quotes(bytes, at, b'"');
                if quotes >= 3 {
                    let extra = (quotes - 3).min(2);
                    out.push_str(&src[run..at + extra]);
                    return Ok((out, at + 3 + extra));
                }
                at += quotes;
            }
            Some(b'\\') => {
                out.push_str(&src[run..at]);
                let blank = at + 1 + skip(&bytes[at + 1..], b" \t");
                at = if bytes.get(blank) == Some(&b'\n') {
                    blank + skip(&bytes[blank..], b" \t\n")
                } else if blank > at + 1 {
                    return Err(Error::Corrupt("toml: invalid escape"));
                } else {
                    escape(src, at + 1, &mut out)?
                };
                run = at;
            }
            Some(b'\n') => at += 1,
            Some(&b) if is_control(b) => return Err(control()),
            Some(_) => at += 1,
        }
    }
}

fn multi_literal(src: &str, start: usize) -> Result<(String, usize)> {
    let bytes = src.as_bytes();
    let begin = start + usize::from(bytes.get(start) == Some(&b'\n'));
    let mut at = begin;
    loop {
        match bytes.get(at) {
            None => return Err(unterminated()),
            Some(b'\'') => {
                let quotes = quotes(bytes, at, b'\'');
                if quotes >= 3 {
                    let extra = (quotes - 3).min(2);
                    return Ok((src[begin..at + extra].to_owned(), at + 3 + extra));
                }
                at += quotes;
            }
            Some(b'\n') => at += 1,
            Some(&b) if is_control(b) => return Err(control()),
            Some(_) => at += 1,
        }
    }
}

/// The escape after a `\` at `src[at - 1]`; returns the index after it.
fn escape(src: &str, at: usize, out: &mut String) -> Result<usize> {
    let c = match src.as_bytes().get(at) {
        Some(b'b') => '\u{8}',
        Some(b't') => '\t',
        Some(b'n') => '\n',
        Some(b'f') => '\u{c}',
        Some(b'r') => '\r',
        Some(b'"') => '"',
        Some(b'\\') => '\\',
        Some(b'u') => return unicode(src, at + 1, 4, out),
        Some(b'U') => return unicode(src, at + 1, 8, out),
        _ => return Err(Error::Corrupt("toml: invalid escape")),
    };
    out.push(c);
    Ok(at + 1)
}

/// `\uXXXX` or `\UXXXXXXXX`: exactly `len` hex digits naming a Unicode scalar
/// value (no surrogates).
fn unicode(src: &str, at: usize, len: usize, out: &mut String) -> Result<usize> {
    let c = src
        .get(at..at + len)
        .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .and_then(char::from_u32)
        .ok_or(Error::Corrupt("toml: invalid unicode escape"))?;
    out.push(c);
    Ok(at + len)
}

/// Control characters other than tab: never raw in a string or comment.
pub(crate) fn is_control(b: u8) -> bool {
    (b < 0x20 && b != b'\t') || b == 0x7F
}

fn quotes(bytes: &[u8], at: usize, quote: u8) -> usize {
    skip(&bytes[at..], &[quote])
}

fn skip(bytes: &[u8], set: &[u8]) -> usize {
    bytes.iter().take_while(|b| set.contains(b)).count()
}

fn unterminated() -> Error {
    Error::Corrupt("toml: unterminated string")
}

fn control() -> Error {
    Error::Corrupt("toml: control character in a string")
}
