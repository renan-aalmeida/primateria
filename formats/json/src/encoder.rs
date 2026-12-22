//! JSON encoder: Python's `json.dumps(value, indent=2, ensure_ascii=False)`,
//! byte for byte, plus a final newline.

use primateria_core::{EncodeOptions, Encoder, Error, Object, Result, Value};

#[derive(Debug, Default, Clone, Copy)]
pub struct JsonEncoder;

impl Encoder for JsonEncoder {
    /// Two-space indent, `,` at line ends, `": "` after keys, `[]` and `{}`
    /// for empty containers. Strings escape only `"`, `\` and control
    /// characters below U+0020 (`\n \r \t \b \f`, the rest `\u00xx`); all else
    /// is written as UTF-8. Floats are Python's `repr`: the shortest text that
    /// reads back to the same `f64`, always with a `.` or an exponent, in
    /// exponent form when the exponent is below -4 or at least 16. `DateTime`
    /// is written as a string.
    ///
    /// `ClassMismatch` for a non-data `Object`;
    /// `WouldLoseData("json: NaN or infinity")` for a non-finite float;
    /// `WouldLoseData("json: binary data")` for `Bytes`;
    /// `UnsupportedFeature("json: unknown value kind")` for a `Value` variant
    /// added to core after this crate.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        encode(obj, Style::Pretty)
    }
}

/// The whole file.
pub(crate) fn encode(obj: &Object, style: Style) -> Result<Vec<u8>> {
    let mut out = String::new();
    // Recursion depth is the value's own depth, which decoders bound by
    // `max_data_depth`.
    write_value(&mut out, obj.data()?, 0, style)?;
    out.push('\n');
    Ok(out.into_bytes())
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Style {
    /// `indent=2`.
    Pretty,
    /// One line, as `json.dumps` with no indent writes it: `", "` between
    /// items and `": "` after keys.
    Line,
    /// `Pretty`, with the `NaN` and `Infinity` of JSON5.
    Json5,
}

pub(crate) fn write_value(
    out: &mut String,
    value: &Value,
    level: usize,
    style: Style,
) -> Result<()> {
    let pretty = style != Style::Line;
    match value {
        Value::Float(float) if !float.is_finite() && style == Style::Json5 => {
            out.push_str(match *float {
                f if f.is_nan() => "NaN",
                f if f > 0.0 => "Infinity",
                _ => "-Infinity",
            });
        }
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Int(int) => out.push_str(&int.to_string()),
        Value::Float(float) => write_float(out, *float)?,
        Value::String(text) | Value::DateTime(text) => write_string(out, text),
        Value::Array(items) if items.is_empty() => out.push_str("[]"),
        Value::Map(entries) if entries.is_empty() => out.push_str("{}"),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                item_start(out, index, level + 1, pretty);
                write_value(out, item, level + 1, style)?;
            }
            if pretty {
                newline(out, level);
            }
            out.push(']');
        }
        Value::Map(entries) => {
            out.push('{');
            for (index, (key, item)) in entries.iter().enumerate() {
                item_start(out, index, level + 1, pretty);
                write_string(out, key);
                out.push_str(": ");
                write_value(out, item, level + 1, style)?;
            }
            if pretty {
                newline(out, level);
            }
            out.push('}');
        }
        Value::Bytes(_) => return Err(Error::WouldLoseData("json: binary data")),
        _ => return Err(Error::UnsupportedFeature("json: unknown value kind")),
    }
    Ok(())
}

/// The `,` after the previous item, then the line of this one, or a space.
fn item_start(out: &mut String, index: usize, level: usize, pretty: bool) {
    if index > 0 {
        out.push(',');
    }
    if pretty {
        newline(out, level);
    } else if index > 0 {
        out.push(' ');
    }
}

fn newline(out: &mut String, level: usize) {
    out.push('\n');
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn write_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Python's `float.__repr__`: the shortest digits that read back to `float`,
/// in exponent form when the exponent is below -4 or at least 16.
fn write_float(out: &mut String, float: f64) -> Result<()> {
    if !float.is_finite() {
        return Err(Error::WouldLoseData("json: NaN or infinity"));
    }
    let (digits, exponent) =
        shortest(float.abs()).ok_or(Error::Corrupt("json: float formatting"))?;
    if float.is_sign_negative() {
        out.push('-');
    }
    if !(-4..16).contains(&exponent) {
        // `1e+16`, `1.5e-07`: a sign and at least two exponent digits.
        let (first, rest) = digits.split_at(1);
        out.push_str(first);
        if !rest.is_empty() {
            out.push('.');
            out.push_str(rest);
        }
        let sign = if exponent < 0 { '-' } else { '+' };
        out.push_str(&format!("e{sign}{:02}", exponent.unsigned_abs()));
    } else if exponent < 0 {
        out.push_str("0.");
        out.push_str(&"0".repeat(exponent.unsigned_abs() as usize - 1));
        out.push_str(&digits);
    } else {
        let point = exponent as usize + 1;
        if digits.len() <= point {
            out.push_str(&digits);
            out.push_str(&"0".repeat(point - digits.len()));
            out.push_str(".0");
        } else {
            let (int, fraction) = digits.split_at(point);
            out.push_str(int);
            out.push('.');
            out.push_str(fraction);
        }
    }
    Ok(())
}

/// The shortest digits that read back to a finite `x >= 0` (never empty),
/// and the decimal exponent of the first one.
///
/// Rust's `{:e}` gives the shortest digits closest to `x`, but when `x` lies
/// exactly halfway between two candidates it rounds the last digit up, where
/// Python (David Gay's `dtoa`) rounds it to even: `98513615423071.125` is
/// `...071.13` in Rust and `...071.12` in Python. So an odd last digit moves
/// down when `x` is exactly that tie and the even digit still reads back.
fn shortest(x: f64) -> Option<(String, i32)> {
    let (mut digits, exponent) = digits_and_exponent(&format!("{x:e}"))?;
    let last = digits.pop()?;
    if u32::from(last) % 2 == 1 {
        let below = format!("{digits}{}", char::from_u32(u32::from(last) - 1)?);
        let tie = Some((format!("{below}5"), exponent));
        let len = below.len();
        // The first test is cheap and rules out almost every float.
        let is_tie = digits_and_exponent(&format!("{x:.len$e}")) == tie
            && digits_and_exponent(&format!("{x:.*e}", exact_precision(x, exponent)))
                .map(|(exact, exponent)| (exact.trim_end_matches('0').to_owned(), exponent))
                == tie;
        if is_tie && format!("{below}e{}", exponent + 1 - len as i32).parse() == Ok(x) {
            return Some((below, exponent));
        }
    }
    digits.push(last);
    Some((digits, exponent))
}

/// Rust's `{:e}` text as its digits, without the point, and its exponent.
fn digits_and_exponent(scientific: &str) -> Option<(String, i32)> {
    let (mantissa, exponent) = scientific.split_once('e')?;
    let digits = mantissa.replace('.', "");
    if digits.is_empty() {
        return None;
    }
    Some((digits, exponent.parse().ok()?))
}

/// The `{:e}` precision that writes `x > 0` exactly, given its decimal
/// exponent: `x = m * 2^k` with `m` odd has `max(0, -k)` fractional digits.
fn exact_precision(x: f64, exponent: i32) -> usize {
    let bits = x.to_bits();
    let biased = (bits >> 52) as i32;
    let (mantissa, shift) = match biased {
        0 => (bits, -1074),
        _ => ((bits & ((1 << 52) - 1)) | (1 << 52), biased - 1075),
    };
    let k = shift + mantissa.trailing_zeros() as i32;
    usize::try_from(exponent + (-k).max(0)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use primateria_core::{Class, Image, ImageBuffer};

    use super::*;

    fn encode(value: Value) -> Result<String> {
        let bytes = JsonEncoder.encode(&Object::Data(value), &EncodeOptions::default())?;
        Ok(String::from_utf8(bytes).expect("UTF-8 output"))
    }

    #[test]
    fn top_level_scalars_and_empty_containers() {
        assert_eq!(encode(Value::Null).unwrap(), "null\n");
        assert_eq!(encode(Value::Bool(true)).unwrap(), "true\n");
        assert_eq!(
            encode(Value::Int(i64::MIN)).unwrap(),
            "-9223372036854775808\n"
        );
        assert_eq!(encode(Value::Array(vec![])).unwrap(), "[]\n");
        assert_eq!(encode(Value::Map(vec![])).unwrap(), "{}\n");
        assert_eq!(
            encode(Value::Array(vec![Value::Map(vec![]), Value::Int(1)])).unwrap(),
            "[\n  {},\n  1\n]\n"
        );
    }

    #[test]
    // The tie literals need every digit: their exact value is the point.
    #[allow(clippy::excessive_precision)]
    fn floats_follow_python_repr() {
        // Each pair is Python 3.13's `repr(float)`.
        for (float, repr) in [
            (1.0, "1.0"),
            (0.1, "0.1"),
            (-0.0, "-0.0"),
            (1e16, "1e+16"),
            (9999999999999998.0, "9999999999999998.0"),
            (1e-7, "1e-07"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (5e-324, "5e-324"),
            (1.5e300, "1.5e+300"),
            (123456789012345678.0, "1.2345678901234568e+17"),
            (-1234.5, "-1234.5"),
            // Exact ties: the last digit rounds to even, where Rust rounds up.
            (-98513615423071.125, "-98513615423071.12"),
            (194612010071747.625, "194612010071747.62"),
            (748434780983150.75, "748434780983150.8"),
        ] {
            assert_eq!(encode(Value::Float(float)).unwrap(), format!("{repr}\n"));
        }
    }

    #[test]
    fn date_times_are_strings() {
        assert_eq!(
            encode(Value::DateTime("1979-05-27T07:32:00Z".into())).unwrap(),
            "\"1979-05-27T07:32:00Z\"\n"
        );
    }

    #[test]
    fn strings_escape_only_quotes_backslashes_and_controls() {
        assert_eq!(
            encode(Value::String(
                "\" \\ / \u{0} \u{1f} \u{7f} é 😀 \u{2028}".into()
            ))
            .unwrap(),
            "\"\\\" \\\\ / \\u0000 \\u001f \u{7f} é 😀 \u{2028}\"\n"
        );
    }

    #[test]
    fn nan_and_infinity_would_lose_data() {
        for float in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let nested = Value::Map(vec![("x".into(), Value::Array(vec![Value::Float(float)]))]);
            for value in [Value::Float(float), nested] {
                assert!(matches!(
                    encode(value),
                    Err(Error::WouldLoseData("json: NaN or infinity"))
                ));
            }
        }
    }

    #[test]
    fn non_data_objects_are_a_class_mismatch() {
        let image = Image::new(ImageBuffer::rgba8(1, 1, vec![0; 4]).unwrap());
        assert!(matches!(
            JsonEncoder.encode(&Object::Image(image), &EncodeOptions::default()),
            Err(Error::ClassMismatch {
                from: Class::Image,
                to: Class::Data
            })
        ));
    }
}
