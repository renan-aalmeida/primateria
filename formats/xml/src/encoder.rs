//! XML encoder: the Primateria XML convention in reverse, indented by 2 spaces.

use std::borrow::Cow;
use std::collections::HashSet;

use primateria_core::{EncodeOptions, Encoder, Error, Limits, Object, Result, Value};

use crate::chars::is_name;

const TOP_LEVEL: &str = "xml: the top level must be a map with one key, the root element";

#[derive(Debug, Default, Clone, Copy)]
pub struct XmlEncoder;

impl Encoder for XmlEncoder {
    /// Writes `<?xml version="1.0" encoding="UTF-8"?>`, then the root element
    /// of the one-key top-level map, by the Primateria XML convention (see the
    /// crate docs).
    ///
    /// Errors: `ClassMismatch` for a non-data `Object`; `check_data_depth` of
    /// `Limits::default()` per element nesting, so every file written is one
    /// our decoder opens with default limits; and `WouldLoseData("xml: ...")`
    /// for anything XML can't hold: see the crate docs.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let Value::Map(entries) = obj.data()? else {
            return Err(Error::WouldLoseData(TOP_LEVEL));
        };
        let [(name, content)] = entries.as_slice() else {
            return Err(Error::WouldLoseData(TOP_LEVEL));
        };
        if matches!(content, Value::Array(_)) {
            return Err(Error::WouldLoseData(
                "xml: the root element cannot be an array",
            ));
        }
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        element(&mut out, name, content, 1)?;
        Ok(out.into_bytes())
    }
}

/// One element, at nesting `depth` (the root is 1), and its trailing newline.
fn element(out: &mut String, name: &str, content: &Value, depth: u32) -> Result<()> {
    Limits::default().check_data_depth(depth)?;
    check_name(name)?;
    indent(out, depth - 1);
    out.push('<');
    out.push_str(name);
    let entries = match content {
        Value::Map(entries) => entries,
        Value::Array(_) => return Err(Error::WouldLoseData("xml: nested arrays")),
        scalar => {
            out.push('>');
            escape(out, &scalar_text(scalar)?, false)?;
            return close(out, name);
        }
    };
    let mut keys = HashSet::new();
    for (key, value) in entries {
        if !keys.insert(&**key) {
            return Err(Error::WouldLoseData("xml: duplicate key"));
        }
        if let Some(attr) = key.strip_prefix('@') {
            check_name(attr)?;
            out.push(' ');
            out.push_str(attr);
            out.push_str("=\"");
            escape(out, &scalar_text(value)?, true)?;
            out.push('"');
        }
    }
    let is_child = |key: &str| !key.starts_with('@') && key != "#text";
    if !entries.iter().any(|(key, _)| is_child(key)) {
        out.push('>');
        if let Some((_, text)) = entries.iter().find(|(key, _)| key == "#text") {
            escape(out, &scalar_text(text)?, false)?;
        }
        return close(out, name);
    }
    out.push_str(">\n");
    for (key, value) in entries {
        if key == "#text" {
            let text = scalar_text(value)?;
            if !text.is_empty() {
                indent(out, depth);
                escape(out, &text, false)?;
                out.push('\n');
            }
        } else if !is_child(key) {
            continue;
        } else if let Value::Array(items) = value {
            if items.is_empty() {
                return Err(Error::WouldLoseData("xml: empty array"));
            }
            for item in items {
                element(out, key, item, depth + 1)?;
            }
        } else {
            element(out, key, value, depth + 1)?;
        }
    }
    indent(out, depth - 1);
    close(out, name)
}

fn close(out: &mut String, name: &str) -> Result<()> {
    out.push_str("</");
    out.push_str(name);
    out.push_str(">\n");
    Ok(())
}

fn indent(out: &mut String, depth: u32) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn check_name(name: &str) -> Result<()> {
    if is_name(name) {
        Ok(())
    } else {
        Err(Error::WouldLoseData(
            "xml: invalid element or attribute name",
        ))
    }
}

/// A scalar as text: `Int` in decimal, `Float` as [`float_text`], `Bool` as
/// `true`/`false`, `String` and `DateTime` as they are.
fn scalar_text<'v>(value: &'v Value<'_>) -> Result<Cow<'v, str>> {
    Ok(match value {
        Value::String(text) | Value::DateTime(text) => Cow::Borrowed(text),
        Value::Int(int) => Cow::Owned(int.to_string()),
        Value::Float(float) => Cow::Owned(float_text(*float)),
        Value::Bool(true) => Cow::Borrowed("true"),
        Value::Bool(false) => Cow::Borrowed("false"),
        Value::Null => return Err(Error::WouldLoseData("xml: null")),
        Value::Bytes(_) => return Err(Error::WouldLoseData("xml: binary data")),
        _ => {
            return Err(Error::WouldLoseData(
                "xml: attributes and #text must be scalars",
            ))
        }
    })
}

/// The shortest text that reads back as the same `f64`, with a `.` or an
/// exponent, as Python's `repr`: `1.0`, `0.1`, `1e+16`, `1.5e-07`, `nan`,
/// `inf`, `-inf`.
fn float_text(float: f64) -> String {
    if float.is_nan() {
        return "nan".to_owned();
    }
    if float.is_infinite() {
        return if float > 0.0 { "inf" } else { "-inf" }.to_owned();
    }
    // Debug is the shortest round trip, with an exponent below 1e-4 and from
    // 1e16 up, like `repr`; only the exponent's spelling differs.
    let text = format!("{float:?}");
    match text.split_once('e') {
        Some((mantissa, exponent)) => {
            let (sign, digits) = match exponent.strip_prefix('-') {
                Some(digits) => ('-', digits),
                None => ('+', exponent),
            };
            format!("{mantissa}e{sign}{digits:0>2}")
        }
        None => text,
    }
}

/// Escapes `&` and `<` everywhere, `>` in text and `"` in attributes. A CR,
/// and a tab or LF in an attribute, become character references, because a
/// parser would read them back as LF or a space.
fn escape(out: &mut String, text: &str, attribute: bool) -> Result<()> {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' if !attribute => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            '\r' => out.push_str("&#13;"),
            '\n' if attribute => out.push_str("&#10;"),
            '\t' if attribute => out.push_str("&#9;"),
            '\t' | '\n' => out.push(c),
            '\0'..='\u{1F}' => return Err(Error::WouldLoseData("xml: control character")),
            '\u{FFFE}' | '\u{FFFF}' => {
                return Err(Error::WouldLoseData("xml: noncharacter U+FFFE or U+FFFF"))
            }
            c => out.push(c),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_read_like_python_repr() {
        for (float, text) in [
            (1.0, "1.0"),
            (0.1, "0.1"),
            (-0.0, "-0.0"),
            (1.5, "1.5"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (1.5e-7, "1.5e-07"),
            (1e15, "1000000000000000.0"),
            (9999999999999998.0, "9999999999999998.0"),
            (1e16, "1e+16"),
            (1.2345678901234568e17, "1.2345678901234568e+17"),
            (1e300, "1e+300"),
            (5e-324, "5e-324"),
            (f64::MAX, "1.7976931348623157e+308"),
            (f64::NAN, "nan"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
        ] {
            assert_eq!(float_text(float), text, "{float:?}");
        }
    }
}
