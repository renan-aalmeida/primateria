//! TOML 1.0 encoder that keeps key order, so decode(encode(v)) == v.

use std::fmt::Write as _;

use midas_core::{EncodeOptions, Encoder, Error, Limits, Object, Result, Value};

use crate::datetime;

/// Writes a `Value::Map` as TOML, deterministically, keys in order.
///
/// In each table, the trailing run of keys whose values are non-empty maps
/// or non-empty arrays of maps become `[sub.table]` and `[[sub]]` sections;
/// every earlier key is written inline, as `k = { ... }` or `k = [{ ... }]`
/// for maps, because a `key = value` after a section would land in it. Empty
/// maps are `{}`. Sections are separated by a blank line; every line ends in
/// `\n`, so an empty map is empty output.
///
/// Keys are bare when they match `[A-Za-z0-9_-]+`, else basic strings.
/// Strings are basic strings with `\"`, `\\`, `\n`, `\t`, `\r`, `\b`, `\f`
/// and `\uXXXX` for other control characters. Floats are the shortest text
/// that reads back the same, always with `.` or `e` (`1.0`, `1e+16`), or
/// `inf`, `-inf`, `nan`. A `DateTime` is written as it is.
///
/// Errors: `ClassMismatch` for a non-data `Object`;
/// `WouldLoseData("toml: the top level must be a table")` unless the value
/// is a `Map`; `WouldLoseData("toml: null")` for a `Null` anywhere;
/// `Corrupt("toml: invalid datetime")` for a `DateTime` that is not a TOML
/// datetime; `LimitExceeded("data depth")` past `Limits::default()`'s depth,
/// so every file written is one our decoder opens with default limits.
#[derive(Debug, Default, Clone, Copy)]
pub struct TomlEncoder;

impl Encoder for TomlEncoder {
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let Value::Map(root) = obj.data()? else {
            return Err(Error::WouldLoseData("toml: the top level must be a table"));
        };
        let mut out = String::new();
        table(&mut out, &mut Vec::new(), root, 1)?;
        Ok(out.into_bytes())
    }
}

/// The keys of the table at `path`, `depth` deep, then its sections.
fn table<'v>(
    out: &mut String,
    path: &mut Vec<&'v str>,
    entries: &'v [(String, Value)],
    depth: u32,
) -> Result<()> {
    Limits::default().check_data_depth(depth)?;
    let split = entries
        .iter()
        .rposition(|(_, value)| !is_section(value))
        .map_or(0, |at| at + 1);
    let (inline, sections) = entries.split_at(split);
    for (key, value) in inline {
        write_key(out, key);
        out.push_str(" = ");
        inline_value(out, value, depth + 1)?;
        out.push('\n');
    }
    for (key, value) in sections {
        path.push(key);
        match value {
            Value::Map(sub) => {
                header(out, path, false);
                table(out, path, sub, depth + 1)?;
            }
            Value::Array(items) => {
                for item in items {
                    if let Value::Map(sub) = item {
                        header(out, path, true);
                        table(out, path, sub, depth + 2)?;
                    }
                }
            }
            _ => {}
        }
        path.pop();
    }
    Ok(())
}

/// A non-empty map, or a non-empty array of maps only.
fn is_section(value: &Value) -> bool {
    match value {
        Value::Map(entries) => !entries.is_empty(),
        Value::Array(items) => {
            !items.is_empty() && items.iter().all(|item| matches!(item, Value::Map(_)))
        }
        _ => false,
    }
}

fn header(out: &mut String, path: &[&str], array: bool) {
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(if array { "[[" } else { "[" });
    for (at, key) in path.iter().enumerate() {
        if at > 0 {
            out.push('.');
        }
        write_key(out, key);
    }
    out.push_str(if array { "]]\n" } else { "]\n" });
}

/// A value on one line; containers are `depth` deep.
fn inline_value(out: &mut String, value: &Value, depth: u32) -> Result<()> {
    match value {
        Value::Null => return Err(Error::WouldLoseData("toml: null")),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(n) => {
            let _ = write!(out, "{n}");
        }
        Value::Float(x) => write_float(out, *x),
        Value::String(s) => write_string(out, s),
        Value::DateTime(s) => {
            if datetime::parse(s.as_bytes()).map(|(_, len)| len) != Some(s.len()) {
                return Err(Error::Corrupt("toml: invalid datetime"));
            }
            out.push_str(s);
        }
        Value::Array(items) => {
            Limits::default().check_data_depth(depth)?;
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push_str(", ");
                }
                inline_value(out, item, depth + 1)?;
            }
            out.push(']');
        }
        Value::Map(entries) => {
            Limits::default().check_data_depth(depth)?;
            if entries.is_empty() {
                out.push_str("{}");
                return Ok(());
            }
            out.push_str("{ ");
            for (at, (key, item)) in entries.iter().enumerate() {
                if at > 0 {
                    out.push_str(", ");
                }
                write_key(out, key);
                out.push_str(" = ");
                inline_value(out, item, depth + 1)?;
            }
            out.push_str(" }");
        }
        Value::Bytes(_) => return Err(Error::WouldLoseData("toml: binary data")),
        _ => return Err(Error::WouldLoseData("toml: unknown value kind")),
    }
    Ok(())
}

fn write_key(out: &mut String, key: &str) {
    let bare = !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if bare {
        out.push_str(key);
    } else {
        write_string(out, key);
    }
}

fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c < ' ' || c == '\u{7f}' => {
                let _ = write!(out, "\\u{:04X}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Python `repr` style: fixed notation for exponents -4..16, else
/// `<digits>e<sign><at least two digits>`; shortest round-trip digits both
/// ways.
fn write_float(out: &mut String, x: f64) {
    if x.is_nan() {
        out.push_str("nan");
    } else if x.is_infinite() {
        out.push_str(if x > 0.0 { "inf" } else { "-inf" });
    } else {
        let scientific = format!("{x:e}");
        let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
        let exponent: i32 = exponent.parse().unwrap_or(0);
        if (-4..16).contains(&exponent) {
            let fixed = x.to_string();
            out.push_str(&fixed);
            if !fixed.contains('.') {
                out.push_str(".0");
            }
        } else {
            let sign = if exponent < 0 { '-' } else { '+' };
            let _ = write!(out, "{mantissa}e{sign}{:02}", exponent.unsigned_abs());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use midas_core::{Image, ImageBuffer};

    fn map(entries: Vec<(&str, Value)>) -> Value {
        Value::Map(
            entries
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect(),
        )
    }

    fn encode(value: Value) -> Result<String> {
        let bytes = TomlEncoder.encode(&Object::Data(value), &EncodeOptions::default())?;
        Ok(String::from_utf8(bytes).expect("UTF-8 output"))
    }

    #[test]
    fn writes_scalars_inline_maps_and_trailing_sections() {
        let value = map(vec![
            ("title", Value::String("x".into())),
            ("early", map(vec![("a", Value::Int(1))])),
            ("empty", map(vec![])),
            (
                "list",
                Value::Array(vec![map(vec![("b", Value::Bool(true))])]),
            ),
            ("n", Value::Int(-3)),
            ("owner", map(vec![("name", Value::String("Tom".into()))])),
            (
                "items",
                Value::Array(vec![map(vec![("id", Value::Int(1))]), map(vec![])]),
            ),
            (
                "deep",
                map(vec![
                    ("k", Value::Float(1.0)),
                    ("sub", map(vec![("z", Value::Int(0))])),
                ]),
            ),
        ]);
        let expected = "\
title = \"x\"
early = { a = 1 }
empty = {}
list = [{ b = true }]
n = -3

[owner]
name = \"Tom\"

[[items]]
id = 1

[[items]]

[deep]
k = 1.0

[deep.sub]
z = 0
";
        assert_eq!(encode(value).unwrap(), expected);
    }

    #[test]
    fn quotes_keys_and_escapes_strings() {
        let value = map(vec![
            ("bare_key-1", Value::Int(1)),
            ("", Value::Int(2)),
            ("a.b", Value::Int(3)),
            ("café", Value::Int(4)),
            (
                "s",
                Value::String("\"\\\n\t\r\u{8}\u{c}\u{1}\u{1f}\u{7f}é🦀".into()),
            ),
        ]);
        let expected = "bare_key-1 = 1\n\"\" = 2\n\"a.b\" = 3\n\"café\" = 4\n\
            s = \"\\\"\\\\\\n\\t\\r\\b\\f\\u0001\\u001F\\u007Fé🦀\"\n";
        assert_eq!(encode(value).unwrap(), expected);
    }

    #[test]
    fn floats_are_shortest_and_always_look_like_floats() {
        for (x, text) in [
            (1.0, "1.0"),
            (-0.0, "-0.0"),
            (0.1, "0.1"),
            (1.5e-7, "1.5e-07"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (1e15, "1000000000000000.0"),
            (1e16, "1e+16"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (5e-324, "5e-324"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
            (f64::NAN, "nan"),
        ] {
            let mut out = String::new();
            write_float(&mut out, x);
            assert_eq!(out, text);
        }
    }

    #[test]
    fn values_toml_cannot_hold_would_lose_data() {
        for value in [
            Value::Null,
            Value::Int(1),
            Value::Array(vec![]),
            Value::String("x".into()),
        ] {
            assert!(matches!(
                encode(value),
                Err(Error::WouldLoseData("toml: the top level must be a table"))
            ));
        }
        for value in [
            map(vec![("a", Value::Null)]),
            map(vec![("a", Value::Array(vec![Value::Int(1), Value::Null]))]),
            map(vec![
                ("a", map(vec![("b", Value::Null)])),
                ("c", Value::Int(1)),
            ]),
            map(vec![(
                "t",
                map(vec![("deep", map(vec![("n", Value::Null)]))]),
            )]),
            map(vec![(
                "aot",
                Value::Array(vec![map(vec![]), map(vec![("n", Value::Null)])]),
            )]),
        ] {
            assert!(matches!(
                encode(value),
                Err(Error::WouldLoseData("toml: null"))
            ));
        }
    }

    #[test]
    fn datetimes_are_written_as_they_are_but_checked() {
        let value = map(vec![
            ("a", Value::DateTime("1979-05-27T07:32:00.5-08:00".into())),
            ("b", Value::DateTime("07:32:00".into())),
        ]);
        assert_eq!(
            encode(value).unwrap(),
            "a = 1979-05-27T07:32:00.5-08:00\nb = 07:32:00\n"
        );
        for bad in ["1979-05-27\nx = 1", "yesterday", "2021-02-30", ""] {
            assert!(
                matches!(
                    encode(map(vec![("a", Value::DateTime(bad.into()))])),
                    Err(Error::Corrupt("toml: invalid datetime"))
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn depth_past_the_default_limit_is_refused() {
        let mut deep = Value::Int(1);
        for _ in 0..128 {
            deep = Value::Array(vec![deep]);
        }
        // root (1) + 127 arrays fit; 128 arrays make 129.
        let Value::Array(inner) = deep.clone() else {
            unreachable!()
        };
        assert!(encode(map(vec![("a", inner[0].clone())])).is_ok());
        assert!(matches!(
            encode(map(vec![("a", deep)])),
            Err(Error::LimitExceeded("data depth"))
        ));
    }

    #[test]
    fn empty_map_is_empty_output_and_images_are_a_class_mismatch() {
        assert_eq!(encode(map(vec![])).unwrap(), "");
        let image = Image::new(ImageBuffer::rgba8(1, 1, vec![0; 4]).unwrap());
        assert!(matches!(
            TomlEncoder.encode(&Object::Image(image), &EncodeOptions::default()),
            Err(Error::ClassMismatch { .. })
        ));
    }
}
