//! XML property lists: `<plist>` around one value, per Apple's
//! PropertyList-1.0 DTD.

use std::borrow::Cow;

use primateria_core::text::{decode_text, InvalidText};
use primateria_core::{datetime, entities, Error, Limits, Result, Value};

use crate::base64;

/// Every value this module builds owns its strings.
type Owned = Value<'static>;

fn corrupt(message: &'static str) -> Error {
    Error::Corrupt(message)
}

pub(crate) fn decode(input: &[u8], limits: &Limits) -> Result<Owned> {
    let text = decode_text(input).map_err(|bad| {
        corrupt(match bad {
            InvalidText::Utf8 => "plist: invalid UTF-8",
            InvalidText::Utf16 => "plist: invalid UTF-16",
        })
    })?;
    let mut parser = Parser {
        lexer: Lexer { s: &text, pos: 0 },
        limits,
        nodes: 0,
    };
    match parser.lexer.tag()? {
        Tag::Start("plist", false) => {}
        _ => return Err(corrupt("plist: no <plist> element")),
    }
    let value = parser.value(1)?;
    if parser.lexer.tag()? != Tag::End("plist") || parser.lexer.tag()? != Tag::Eof {
        return Err(corrupt("plist: content after the value"));
    }
    Ok(value)
}

#[derive(Debug, PartialEq)]
enum Tag<'s> {
    /// A start tag, and whether it closes itself (`<true/>`).
    Start(&'s str, bool),
    End(&'s str),
    Eof,
}

struct Lexer<'s> {
    s: &'s str,
    pos: usize,
}

impl<'s> Lexer<'s> {
    /// Skips comments, processing instructions, the doctype and whitespace.
    fn skip_markup(&mut self) -> Result<()> {
        loop {
            let rest = &self.s[self.pos..];
            let trimmed = rest.trim_start_matches([' ', '\t', '\n', '\r']);
            self.pos += rest.len() - trimmed.len();
            let close = if trimmed.starts_with("<!--") {
                "-->"
            } else if trimmed.starts_with("<?") {
                "?>"
            } else if trimmed.starts_with("<!DOCTYPE") {
                ">"
            } else {
                return Ok(());
            };
            let end = trimmed
                .find(close)
                .ok_or(corrupt("plist: unterminated markup"))?;
            self.pos += end + close.len();
        }
    }

    /// The next tag; text before it must be whitespace.
    fn tag(&mut self) -> Result<Tag<'s>> {
        self.skip_markup()?;
        let rest = &self.s[self.pos..];
        if rest.is_empty() {
            return Ok(Tag::Eof);
        }
        if !rest.starts_with('<') {
            return Err(corrupt("plist: text outside a value"));
        }
        let end = rest.find('>').ok_or(corrupt("plist: unterminated tag"))?;
        let inner = &rest[1..end];
        self.pos += end + 1;
        if let Some(name) = inner.strip_prefix('/') {
            return Ok(Tag::End(name.trim_end()));
        }
        let empty = inner.ends_with('/');
        let inner = inner.strip_suffix('/').unwrap_or(inner);
        let name = inner
            .split([' ', '\t', '\n', '\r'])
            .next()
            .unwrap_or_default();
        Ok(Tag::Start(name, empty))
    }

    /// Text up to the end tag `name`, with references and CDATA resolved.
    fn text(&mut self, name: &str) -> Result<String> {
        let mut out = String::new();
        loop {
            let rest = &self.s[self.pos..];
            if let Some(after) = rest.strip_prefix("<![CDATA[") {
                let end = after
                    .find("]]>")
                    .ok_or(corrupt("plist: unterminated CDATA"))?;
                out.push_str(&after[..end]);
                self.pos += 9 + end + 3;
                continue;
            }
            if rest.starts_with("<!--") {
                let end = rest
                    .find("-->")
                    .ok_or(corrupt("plist: unterminated markup"))?;
                self.pos += end + 3;
                continue;
            }
            if rest.starts_with('<') {
                return match self.tag()? {
                    Tag::End(end) if end == name => Ok(out),
                    _ => Err(corrupt("plist: element inside a text value")),
                };
            }
            let len = rest.find(['<', '&']).unwrap_or(rest.len());
            if len == 0 && rest.is_empty() {
                return Err(corrupt("plist: unterminated element"));
            }
            out.push_str(&rest[..len]);
            self.pos += len;
            if self.s[self.pos..].starts_with('&') {
                let rest = &self.s[self.pos..];
                let (text, used) = if rest.starts_with("&apos;") {
                    ("'".to_owned(), 6)
                } else {
                    entities::decode(rest).ok_or(corrupt("plist: unknown character reference"))?
                };
                out.push_str(&text);
                self.pos += used;
            }
        }
    }
}

struct Parser<'s, 'l> {
    lexer: Lexer<'s>,
    limits: &'l Limits,
    nodes: u64,
}

impl Parser<'_, '_> {
    fn value(&mut self, depth: u32) -> Result<Owned> {
        match self.lexer.tag()? {
            Tag::Start(name, empty) => self.element(name, empty, depth),
            _ => Err(corrupt("plist: expected a value")),
        }
    }

    fn element(&mut self, name: &str, empty: bool, depth: u32) -> Result<Owned> {
        self.nodes += 1;
        self.limits.check_data_nodes(self.nodes)?;
        let text = |parser: &mut Self| -> Result<String> {
            if empty {
                Ok(String::new())
            } else {
                parser.lexer.text(name)
            }
        };
        Ok(match name {
            "dict" => {
                self.limits.check_data_depth(depth)?;
                let mut entries = Vec::new();
                if !empty {
                    loop {
                        match self.lexer.tag()? {
                            Tag::End("dict") => break,
                            Tag::Start("key", key_empty) => {
                                let key = if key_empty {
                                    String::new()
                                } else {
                                    self.lexer.text("key")?
                                };
                                let value = self.value(depth + 1)?;
                                entries.push((Cow::Owned(key), value));
                            }
                            _ => return Err(corrupt("plist: dict entry without a <key>")),
                        }
                    }
                }
                let mut keys: Vec<&str> = entries.iter().map(|(key, _)| &**key).collect();
                keys.sort_unstable();
                if keys.windows(2).any(|pair| pair[0] == pair[1]) {
                    return Err(corrupt("plist: duplicate key"));
                }
                Value::Map(entries)
            }
            "array" => {
                self.limits.check_data_depth(depth)?;
                let mut items = Vec::new();
                if !empty {
                    loop {
                        match self.lexer.tag()? {
                            Tag::End("array") => break,
                            Tag::Start(name, empty) => {
                                items.push(self.element(name, empty, depth + 1)?)
                            }
                            _ => return Err(corrupt("plist: unterminated array")),
                        }
                    }
                }
                Value::Array(items)
            }
            "string" => Value::String(Cow::Owned(text(self)?)),
            "integer" => Value::Int(integer(text(self)?.trim())?),
            "real" => Value::Float(real(text(self)?.trim())?),
            "true" | "false" => {
                if !empty && !text(self)?.trim().is_empty() {
                    return Err(corrupt("plist: text inside a boolean"));
                }
                Value::Bool(name == "true")
            }
            "date" => {
                let text = text(self)?;
                let millis =
                    datetime::to_millis(text.trim()).ok_or(corrupt("plist: invalid date"))?;
                let text = datetime::from_millis(millis).ok_or(Error::UnsupportedFeature(
                    "plist: date outside years 0000 to 9999",
                ))?;
                Value::DateTime(Cow::Owned(text))
            }
            "data" => Value::Bytes(
                base64::decode(&text(self)?).ok_or(corrupt("plist: invalid base64 data"))?,
            ),
            _ => return Err(corrupt("plist: unknown element")),
        })
    }
}

/// Decimal, or hexadecimal after `0x`, with an optional sign.
fn integer(text: &str) -> Result<i64> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let magnitude = match digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => digits.parse::<u64>(),
    }
    .map_err(|_| corrupt("plist: invalid integer"))?;
    let value = if negative {
        0i64.checked_sub_unsigned(magnitude)
    } else {
        i64::try_from(magnitude).ok()
    };
    value.ok_or(Error::WouldLoseData("plist: integer outside 64-bit range"))
}

fn real(text: &str) -> Result<f64> {
    match text.to_ascii_lowercase().as_str() {
        "nan" => Ok(f64::NAN),
        "inf" | "+inf" | "infinity" | "+infinity" => Ok(f64::INFINITY),
        "-inf" | "-infinity" => Ok(f64::NEG_INFINITY),
        lower => lower
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .ok_or(corrupt("plist: invalid real")),
    }
}
