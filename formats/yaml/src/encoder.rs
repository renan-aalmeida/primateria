//! YAML encoder: block style, 2-space indentation, plain scalars where safe.

use std::fmt::Write;

use primateria_core::{EncodeOptions, Encoder, Error, Object, Result, Value};

use crate::schema::resolve_plain;

/// YAML 1.1 booleans: plain strings in 1.2, but quoted so that 1.1 readers
/// (PyYAML, older tools) do not turn them into bools.
const YAML_1_1_BOOLS: [&str; 16] = [
    "y", "Y", "yes", "Yes", "YES", "n", "N", "no", "No", "NO", "on", "On", "ON", "off", "Off",
    "OFF",
];

#[derive(Debug, Default, Clone, Copy)]
pub struct YamlEncoder;

impl Encoder for YamlEncoder {
    /// Block style with 2-space indentation; `{}` and `[]` for empty
    /// collections; a root scalar alone on its line; ends with `\n`.
    ///
    /// `ClassMismatch` for a non-data `Object`.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let mut out = String::new();
        node(&mut out, obj.data()?, 0)?;
        Ok(out.into_bytes())
    }
}

fn is_block(value: &Value) -> bool {
    match value {
        Value::Map(entries) => !entries.is_empty(),
        Value::Array(items) => !items.is_empty(),
        _ => false,
    }
}

fn pad(out: &mut String, indent: usize) {
    out.extend(std::iter::repeat_n(' ', indent));
}

/// Writes `value` from the current position; a collection's later lines are
/// indented by `indent`, so a map in a sequence starts on the dash line.
fn node(out: &mut String, value: &Value, indent: usize) -> Result<()> {
    match value {
        Value::Map(entries) if !entries.is_empty() => {
            for (i, (key, value)) in entries.iter().enumerate() {
                if i > 0 {
                    pad(out, indent);
                }
                string(out, key);
                out.push(':');
                if is_block(value) {
                    out.push('\n');
                    pad(out, indent + 2);
                    node(out, value, indent + 2)?;
                } else {
                    out.push(' ');
                    scalar(out, value)?;
                }
            }
            Ok(())
        }
        Value::Array(items) if !items.is_empty() => {
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    pad(out, indent);
                }
                out.push_str("- ");
                node(out, item, indent + 2)?;
            }
            Ok(())
        }
        _ => scalar(out, value),
    }
}

/// A scalar or an empty collection, and the line break after it.
fn scalar(out: &mut String, value: &Value) -> Result<()> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(x) => float(out, *x),
        Value::String(s) | Value::DateTime(s) => string(out, s),
        Value::Map(_) => out.push_str("{}"),
        Value::Array(_) => out.push_str("[]"),
        Value::Bytes(_) => return Err(Error::WouldLoseData("yaml: binary data")),
        _ => return Err(Error::UnsupportedFeature("yaml: unknown value kind")),
    }
    out.push('\n');
    Ok(())
}

/// Python `repr` style: the shortest round-trip digits, fixed notation for
/// exponents -4 to 15, and always a `.` or an `e`.
fn float(out: &mut String, x: f64) {
    if x.is_nan() {
        return out.push_str(".nan");
    }
    if x.is_infinite() {
        return out.push_str(if x > 0.0 { ".inf" } else { "-.inf" });
    }
    let sci = format!("{:e}", x.abs());
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits = mantissa.replace('.', "");
    if x.is_sign_negative() {
        out.push('-');
    }
    if !(-4..16).contains(&exp) {
        let (first, rest) = digits.split_at(1);
        out.push_str(first);
        if !rest.is_empty() {
            out.push('.');
            out.push_str(rest);
        }
        let sign = if exp < 0 { '-' } else { '+' };
        let _ = write!(out, "e{sign}{:02}", exp.unsigned_abs());
    } else if exp >= 0 {
        let int_len = exp as usize + 1;
        if digits.len() <= int_len {
            out.push_str(&digits);
            out.extend(std::iter::repeat_n('0', int_len - digits.len()));
            out.push_str(".0");
        } else {
            let (int, frac) = digits.split_at(int_len);
            out.push_str(int);
            out.push('.');
            out.push_str(frac);
        }
    } else {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', exp.unsigned_abs() as usize - 1));
        out.push_str(&digits);
    }
}

fn string(out: &mut String, s: &str) {
    if needs_quotes(s) {
        quoted(out, s);
    } else {
        out.push_str(s);
    }
}

/// Printable and not a line break in YAML 1.1 or 1.2.
fn plain_safe(c: char) -> bool {
    matches!(c, ' '..='~')
        || (c >= '\u{A0}'
            && !matches!(
                c,
                '\u{2028}' | '\u{2029}' | '\u{FEFF}' | '\u{FFFE}' | '\u{FFFF}'
            ))
}

/// Whether `s` written plain would read back as something else or not parse.
fn needs_quotes(s: &str) -> bool {
    let Some(first) = s.chars().next() else {
        return true;
    };
    "-?:,[]{}#&*!|>'\"%@` ".contains(first)
        || s.ends_with([' ', ':'])
        || s.contains(": ")
        || s.contains(" #")
        || s.starts_with("...")
        || !s.chars().all(plain_safe)
        || YAML_1_1_BOOLS.contains(&s)
        || !matches!(resolve_plain(s), Ok(Value::String(_)))
}

fn quoted(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\0' => out.push_str("\\0"),
            '\u{2028}' => out.push_str("\\L"),
            '\u{2029}' => out.push_str("\\P"),
            c if c < ' ' || ('\u{7F}'..='\u{9F}').contains(&c) => {
                let _ = write!(out, "\\x{:02X}", u32::from(c));
            }
            '\u{FEFF}' | '\u{FFFE}' | '\u{FFFF}' => {
                let _ = write!(out, "\\u{:04X}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repr(x: f64) -> String {
        let mut out = String::new();
        float(&mut out, x);
        out
    }

    #[test]
    fn floats_match_python_repr() {
        // Each right side is Python 3.13's repr() of the left.
        for (x, python) in [
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (1.0, "1.0"),
            (100.0, "100.0"),
            (1234.5, "1234.5"),
            (0.1, "0.1"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (1.5e-7, "1.5e-07"),
            (1e15, "1000000000000000.0"),
            (1e16, "1e+16"),
            (1.5e16, "1.5e+16"),
            (9999999999999998.0, "9999999999999998.0"),
            (123456789012345680.0, "1.2345678901234568e+17"),
            (1e22, "1e+22"),
            (f64::MAX, "1.7976931348623157e+308"),
            (5e-324, "5e-324"),
            (-2.5e-300, "-2.5e-300"),
            (f64::INFINITY, ".inf"),
            (f64::NEG_INFINITY, "-.inf"),
            (f64::NAN, ".nan"),
        ] {
            assert_eq!(repr(x), python, "{x:e}");
        }
    }

    #[test]
    fn quotes_only_what_needs_it() {
        for plain in [
            "a",
            "hello world",
            "a:b",
            "a#b",
            "a,b",
            "x-y",
            "1.0.0",
            "~x",
            "日本語",
            "<<",
            "a - b",
        ] {
            assert!(!needs_quotes(plain), "{plain:?}");
        }
        for quoted in [
            "",
            " a",
            "a ",
            "a:",
            "a: b",
            "a #b",
            "#a",
            "- a",
            "-",
            "? a",
            "[a",
            "{a",
            "*a",
            "&a",
            "!a",
            "|",
            ">",
            "'a",
            "\"a",
            "%a",
            "@a",
            "`a",
            "...",
            "a\nb",
            "a\tb",
            "\u{85}",
            "\u{2028}",
            "\u{FEFF}a",
            "yes",
            "No",
            "on",
            "OFF",
            "null",
            "~",
            "true",
            "1",
            "-1",
            "0x1F",
            "0o7",
            "1.5",
            ".inf",
            ".nan",
            "99999999999999999999",
            "1e400",
        ] {
            assert!(needs_quotes(quoted), "{quoted:?}");
        }
    }

    #[test]
    fn escapes_what_is_not_printable() {
        let mut out = String::new();
        quoted(
            &mut out,
            "\"\\\n\t\r\0\x07\x7F\u{85}\u{2028}\u{2029}\u{FEFF}é",
        );
        assert_eq!(out, r#""\"\\\n\t\r\0\x07\x7F\x85\L\P\uFEFFé""#);
    }
}
