use std::borrow::Cow;

/// A structured-data value (JSON, YAML, TOML, CSV, XML, MessagePack, CBOR).
///
/// `Map` keeps source order and its keys are unique: decoders reject
/// duplicates. `DateTime` holds RFC 3339 text (TOML datetimes). `Bytes` is
/// binary data (MessagePack `bin`, CBOR byte strings); text formats refuse it
/// with `WouldLoseData`.
///
/// Strings and map keys may borrow from the decoder's input (`'a`), so a
/// decode copies no text it can point at; `into_owned` frees a value from it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Value<'a> {
    /// No value: JSON and YAML `null`, MessagePack and CBOR nil.
    Null,
    /// A boolean.
    Bool(bool),
    /// A whole number that fits in an `i64`.
    Int(i64),
    /// A floating-point number.
    Float(f64),
    /// Text.
    String(Cow<'a, str>),
    /// An RFC 3339 date, time or datetime, as written.
    DateTime(Cow<'a, str>),
    /// An ordered list.
    Array(Vec<Value<'a>>),
    /// Key-value pairs in source order, keys unique.
    Map(Vec<(Cow<'a, str>, Value<'a>)>),
    /// Binary data.
    Bytes(Vec<u8>),
}

impl Value<'_> {
    /// The same value with every string owned, so it outlives the input.
    pub fn into_owned(self) -> Value<'static> {
        match self {
            Value::Null => Value::Null,
            Value::Bool(b) => Value::Bool(b),
            Value::Int(i) => Value::Int(i),
            Value::Float(f) => Value::Float(f),
            Value::String(s) => Value::String(Cow::Owned(s.into_owned())),
            Value::DateTime(s) => Value::DateTime(Cow::Owned(s.into_owned())),
            Value::Array(items) => Value::Array(items.into_iter().map(Value::into_owned).collect()),
            Value::Map(entries) => Value::Map(
                entries
                    .into_iter()
                    .map(|(k, v)| (Cow::Owned(k.into_owned()), v.into_owned()))
                    .collect(),
            ),
            Value::Bytes(b) => Value::Bytes(b),
        }
    }

    /// The text that a table shows for a value: a float as Python's `repr` writes it
    /// (`1.0`, `1e+16`, `nan`), and `true` or `false`. `None` for a null, a list, a map
    /// or bytes.
    pub fn to_text(&self) -> Option<Cow<'_, str>> {
        Some(match self {
            Value::String(text) | Value::DateTime(text) => Cow::Borrowed(text),
            Value::Int(int) => Cow::Owned(int.to_string()),
            Value::Float(float) => Cow::Owned(python_repr(*float)),
            Value::Bool(bool) => Cow::Borrowed(if *bool { "true" } else { "false" }),
            Value::Null | Value::Array(_) | Value::Map(_) | Value::Bytes(_) => return None,
        })
    }
}

/// Python's `repr(float)`: the shortest round-trip digits, positional for
/// exponents -4..=15 with at least one digit after the point, else
/// `d[.ddd]e±XX`.
fn python_repr(float: f64) -> String {
    if float.is_nan() {
        return "nan".into();
    }
    if float.is_infinite() {
        return if float > 0.0 { "inf" } else { "-inf" }.into();
    }
    // `{:e}` gives the shortest round-trip digits: `-1.25e-7`, `1e16`, `0e0`.
    let scientific = format!("{float:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(mantissa) => ("-", mantissa),
        None => ("", mantissa),
    };
    let digits = mantissa.replace('.', "");
    match usize::try_from(exponent) {
        Ok(point) if point < 16 => {
            let point = point + 1;
            if digits.len() <= point {
                format!("{sign}{digits}{}.0", "0".repeat(point - digits.len()))
            } else {
                format!("{sign}{}.{}", &digits[..point], &digits[point..])
            }
        }
        Err(_) if exponent >= -4 => {
            let zeros = "0".repeat(exponent.unsigned_abs() as usize - 1);
            format!("{sign}0.{zeros}{digits}")
        }
        _ => {
            let (lead, rest) = digits.split_at(1.min(digits.len()));
            let point = if rest.is_empty() { "" } else { "." };
            let exp_sign = if exponent < 0 { '-' } else { '+' };
            format!(
                "{sign}{lead}{point}{rest}e{exp_sign}{:02}",
                exponent.unsigned_abs()
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn into_owned_keeps_the_value_and_drops_the_borrow() {
        let input = String::from("text");
        let borrowed = Value::Map(vec![(
            Cow::Borrowed(&input[..1]),
            Value::Array(vec![Value::String(Cow::Borrowed(&input[1..])), Value::Null]),
        )]);
        let owned: Value<'static> = borrowed.clone().into_owned();
        drop(input);
        assert_eq!(
            owned,
            Value::Map(vec![(
                "t".into(),
                Value::Array(vec![Value::String("ext".into()), Value::Null])
            )])
        );
    }

    #[test]
    fn floats_match_python_repr() {
        // Python 3.13's repr() of the same values.
        let cases = [
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (1.0, "1.0"),
            (-1.5, "-1.5"),
            (0.1, "0.1"),
            (0.1 + 0.2, "0.30000000000000004"),
            (1e15, "1000000000000000.0"),
            (1e16, "1e+16"),
            (-2.5e15, "-2500000000000000.0"),
            (123456789012345680.0, "1.2345678901234568e+17"),
            (1e-4, "0.0001"),
            (1e-5, "1e-05"),
            (0.00012345, "0.00012345"),
            (1.5e-7, "1.5e-07"),
            (2.5e-5, "2.5e-05"),
            (5e-324, "5e-324"),
            (f64::MAX, "1.7976931348623157e+308"),
            (9007199254740992.0, "9007199254740992.0"),
            (100.0, "100.0"),
            (1e22, "1e+22"),
            (1e100, "1e+100"),
            (std::f64::consts::PI, "3.141592653589793"),
            (1234.5678, "1234.5678"),
            (0.3, "0.3"),
            (f64::NAN, "nan"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
        ];
        for (float, repr) in cases {
            assert_eq!(Value::Float(float).to_text().unwrap(), repr, "{float:e}");
        }
    }

    #[test]
    fn only_single_values_have_a_text() {
        let text = |value: Value| value.to_text().map(Cow::into_owned);
        assert_eq!(text(Value::Int(-3)).unwrap(), "-3");
        assert_eq!(text(Value::Bool(true)).unwrap(), "true");
        assert_eq!(
            text(Value::DateTime("2026-12-24".into())).unwrap(),
            "2026-12-24"
        );
        assert_eq!(text(Value::String("".into())).unwrap(), "");
        for none in [
            Value::Null,
            Value::Bytes(vec![1]),
            Value::Array(Vec::new()),
            Value::Map(Vec::new()),
        ] {
            assert_eq!(none.to_text(), None);
        }
    }
}
