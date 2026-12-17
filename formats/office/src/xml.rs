//! A pull tokenizer for the XML inside an Office package: start and end tags
//! with attributes, and text with references resolved. Namespace prefixes are
//! kept as written (`w:p`); Office writes the conventional ones.

use std::borrow::Cow;

use primateria_core::{entities, Error, Result};

#[derive(Debug, PartialEq)]
pub(crate) enum Token<'s> {
    /// A start tag (`self_closing` for `<x/>`), its attribute text unparsed.
    Start {
        name: &'s str,
        attrs: &'s str,
        self_closing: bool,
    },
    End(&'s str),
    Text(Cow<'s, str>),
}

pub(crate) struct Tokens<'s> {
    s: &'s str,
    pos: usize,
}

const BAD: Error = Error::Corrupt("office: malformed XML");

impl<'s> Tokens<'s> {
    /// `bytes` as UTF-8 (Office writes UTF-8; a BOM is skipped).
    pub(crate) fn new(bytes: &'s [u8]) -> Result<Self> {
        let s =
            std::str::from_utf8(bytes).map_err(|_| Error::Corrupt("office: XML is not UTF-8"))?;
        Ok(Self {
            s: s.strip_prefix('\u{FEFF}').unwrap_or(s),
            pos: 0,
        })
    }

    pub(crate) fn next_token(&mut self) -> Result<Option<Token<'s>>> {
        loop {
            let rest = &self.s[self.pos..];
            if rest.is_empty() {
                return Ok(None);
            }
            if !rest.starts_with('<') {
                let len = rest.find('<').unwrap_or(rest.len());
                self.pos += len;
                return Ok(Some(Token::Text(unescape(&rest[..len])?)));
            }
            let skip = [("<?", "?>"), ("<!--", "-->"), ("<!DOCTYPE", ">")]
                .iter()
                .find(|(open, _)| rest.starts_with(open));
            if let Some((_, close)) = skip {
                self.pos += rest.find(close).ok_or(BAD)? + close.len();
                continue;
            }
            if let Some(after) = rest.strip_prefix("<![CDATA[") {
                let end = after.find("]]>").ok_or(BAD)?;
                self.pos += 9 + end + 3;
                return Ok(Some(Token::Text(Cow::Borrowed(&after[..end]))));
            }
            let end = tag_end(rest).ok_or(BAD)?;
            let inner = &rest[1..end];
            self.pos += end + 1;
            if let Some(name) = inner.strip_prefix('/') {
                return Ok(Some(Token::End(name.trim_end())));
            }
            let self_closing = inner.ends_with('/');
            let inner = inner.strip_suffix('/').unwrap_or(inner);
            let split = inner
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(inner.len());
            return Ok(Some(Token::Start {
                name: &inner[..split],
                attrs: &inner[split..],
                self_closing,
            }));
        }
    }
}

/// The `>` closing the tag that starts `rest`, skipping quoted values.
fn tag_end(rest: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in rest.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if c == q => quote = None,
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

/// The value of attribute `name` in a tag's attribute text, unescaped.
pub(crate) fn attr<'s>(attrs: &'s str, name: &str) -> Option<Cow<'s, str>> {
    let mut rest = attrs;
    loop {
        rest = rest.trim_start();
        let eq = rest.find('=')?;
        let key = rest[..eq].trim_end();
        let after = rest[eq + 1..].trim_start();
        let quote = after.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let close = after[1..].find(quote)? + 1;
        if key == name {
            return unescape(&after[1..close]).ok();
        }
        rest = &after[close + 1..];
    }
}

/// Text with `&...;` references resolved.
pub(crate) fn unescape(text: &str) -> Result<Cow<'_, str>> {
    if !text.contains('&') {
        return Ok(Cow::Borrowed(text));
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let (decoded, used) = if rest.starts_with("&apos;") {
            ("'".to_owned(), 6)
        } else {
            entities::decode(rest).ok_or(BAD)?
        };
        out.push_str(&decoded);
        rest = &rest[used..];
    }
    out.push_str(rest);
    Ok(Cow::Owned(out))
}

/// Appends `text` escaped for XML content and attribute values; `false` if
/// it holds a character XML 1.0 cannot (a control character other than tab,
/// line feed or carriage return, U+FFFE or U+FFFF).
pub(crate) fn escape(out: &mut String, text: &str) -> bool {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // Kept as characters, a carriage return would read back as a line feed.
            '\r' => out.push_str("&#13;"),
            '\t' | '\n' => out.push(c),
            '\0'..='\x1f' | '\u{fffe}' | '\u{ffff}' => return false,
            _ => out.push(c),
        }
    }
    true
}
