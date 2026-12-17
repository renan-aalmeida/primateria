//! The YAML 1.2 core schema for untagged plain scalars.

use primateria_core::{Error, Result};

/// Every value this module builds owns its strings.
type Value = primateria_core::Value<'static>;

/// The value of an untagged plain scalar: null, bool, int (decimal with an
/// optional sign, `0o` octal, `0x` hex), float (`.inf`, `.nan`, decimals with
/// a fraction or an exponent), else the text as a string.
///
/// `WouldLoseData` for an int outside i64 or a decimal float that overflows.
pub(crate) fn resolve_plain(text: &str) -> Result<Value> {
    Ok(match text {
        "" | "~" | "null" | "Null" | "NULL" => Value::Null,
        "true" | "True" | "TRUE" => Value::Bool(true),
        "false" | "False" | "FALSE" => Value::Bool(false),
        ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" => Value::Float(f64::INFINITY),
        "-.inf" | "-.Inf" | "-.INF" => Value::Float(f64::NEG_INFINITY),
        ".nan" | ".NaN" | ".NAN" => Value::Float(f64::NAN),
        _ => return number(text).unwrap_or_else(|| Ok(Value::String(text.to_owned().into()))),
    })
}

/// `Some` when `text` matches a core-schema int or float pattern.
fn number(text: &str) -> Option<Result<Value>> {
    let int = |parsed: std::result::Result<i64, _>| {
        parsed
            .map(Value::Int)
            .map_err(|_| Error::WouldLoseData("yaml: integer out of i64 range"))
    };
    if let Some(hex) = text.strip_prefix("0x") {
        return digits(hex, 16).then(|| int(i64::from_str_radix(hex, 16)));
    }
    if let Some(oct) = text.strip_prefix("0o") {
        return digits(oct, 8).then(|| int(i64::from_str_radix(oct, 8)));
    }
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    if digits(unsigned, 10) {
        return Some(int(text.parse()));
    }
    if !is_float(unsigned) {
        return None;
    }
    let x: f64 = text.parse().ok()?;
    Some(if x.is_finite() {
        Ok(Value::Float(x))
    } else {
        Err(Error::WouldLoseData("yaml: float out of range"))
    })
}

fn digits(text: &str, radix: u32) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_digit(radix))
}

/// `( \. [0-9]+ | [0-9]+ ( \. [0-9]* )? ) ( [eE] [-+]? [0-9]+ )?`, unsigned.
fn is_float(text: &str) -> bool {
    let (mantissa, exp) = match text.find(['e', 'E']) {
        Some(at) => (&text[..at], Some(&text[at + 1..])),
        None => (text, None),
    };
    let mantissa_ok = match mantissa.split_once('.') {
        Some((int, frac)) => {
            (digits(int, 10) && (frac.is_empty() || digits(frac, 10)))
                || (int.is_empty() && digits(frac, 10))
        }
        None => digits(mantissa, 10),
    };
    mantissa_ok && exp.is_none_or(|exp| digits(exp.strip_prefix(['-', '+']).unwrap_or(exp), 10))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(text: &str) -> Value {
        resolve_plain(text).unwrap()
    }

    #[test]
    fn null_bool_and_special_floats() {
        for text in ["", "~", "null", "Null", "NULL"] {
            assert_eq!(resolve(text), Value::Null, "{text:?}");
        }
        for text in ["true", "True", "TRUE"] {
            assert_eq!(resolve(text), Value::Bool(true));
        }
        for text in ["false", "False", "FALSE"] {
            assert_eq!(resolve(text), Value::Bool(false));
        }
        for text in [".inf", ".Inf", ".INF", "+.inf"] {
            assert_eq!(resolve(text), Value::Float(f64::INFINITY));
        }
        assert_eq!(resolve("-.INF"), Value::Float(f64::NEG_INFINITY));
        assert!(matches!(resolve(".NaN"), Value::Float(x) if x.is_nan()));
    }

    #[test]
    fn ints() {
        assert_eq!(resolve("0"), Value::Int(0));
        assert_eq!(resolve("-17"), Value::Int(-17));
        assert_eq!(resolve("+12345"), Value::Int(12345));
        assert_eq!(resolve("007"), Value::Int(7));
        assert_eq!(resolve("0o14"), Value::Int(12));
        assert_eq!(resolve("0xC"), Value::Int(12));
        assert_eq!(resolve("0xff"), Value::Int(255));
        assert_eq!(resolve("-9223372036854775808"), Value::Int(i64::MIN));
        assert_eq!(resolve("0x7FFFFFFFFFFFFFFF"), Value::Int(i64::MAX));
        for text in [
            "9223372036854775808",
            "-9223372036854775809",
            "0x8000000000000000",
            "0o1000000000000000000000",
        ] {
            assert!(
                matches!(resolve_plain(text), Err(Error::WouldLoseData(_))),
                "{text}"
            );
        }
    }

    #[test]
    fn floats() {
        for (text, x) in [
            ("1.5", 1.5),
            ("-1.5", -1.5),
            ("1.", 1.0),
            (".5", 0.5),
            ("+.5", 0.5),
            ("1e3", 1000.0),
            ("1.23015e+3", 1230.15),
            ("12.3015e+02", 1230.15),
            ("6.8523015E-5", 6.8523015e-5),
            ("-0.0", -0.0),
        ] {
            assert_eq!(resolve(text), Value::Float(x), "{text}");
        }
        assert!(matches!(
            resolve_plain("1e400"),
            Err(Error::WouldLoseData("yaml: float out of range"))
        ));
    }

    #[test]
    fn everything_else_is_a_string() {
        for text in [
            "yes",
            "no",
            "on",
            "off",
            "Y",
            "n",
            "nul",
            "TRue",
            ".",
            "-",
            "+",
            "1.2.3",
            "1e",
            "e3",
            "0x",
            "0o8",
            "0xg",
            "-0x1",
            "1_000",
            "0b101",
            "inf",
            "nan",
            ".infinity",
            "1:20",
            "2001-12-14",
            "hello world",
        ] {
            assert_eq!(
                resolve(text),
                Value::String(text.to_owned().into()),
                "{text}"
            );
        }
    }
}
