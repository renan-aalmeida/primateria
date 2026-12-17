//! TOML 1.0 integers and floats, from a token of `[0-9A-Za-z_.+-]` bytes.

use primateria_core::{Error, Result};

/// Every value this module builds owns its strings.
type Value = primateria_core::Value<'static>;

/// Integers: decimal with an optional sign and no leading zero, or `0x`,
/// `0o`, `0b` without a sign; `_` only between digits; i64 range, else
/// `Corrupt("toml: integer out of range")`. Floats: a decimal integer part,
/// then a fraction, an exponent or both, or `inf`/`nan` with an optional
/// sign. Every `nan` is the same quiet NaN: its sign is not kept.
pub(crate) fn number(token: &[u8]) -> Result<Value> {
    let (negative, body) = match token {
        [b'+', rest @ ..] => (false, rest),
        [b'-', rest @ ..] => (true, rest),
        _ => (false, token),
    };
    match body {
        b"inf" if negative => return Ok(Value::Float(f64::NEG_INFINITY)),
        b"inf" => return Ok(Value::Float(f64::INFINITY)),
        b"nan" => return Ok(Value::Float(f64::NAN)),
        _ => {}
    }
    let radix = match body {
        [b'0', b'x', digits @ ..] => Some((16, digits)),
        [b'0', b'o', digits @ ..] => Some((8, digits)),
        [b'0', b'b', digits @ ..] => Some((2, digits)),
        _ => None,
    };
    match radix {
        Some(_) if body.len() != token.len() => Err(invalid()),
        Some((radix, digits)) => radix_integer(digits, radix),
        None => decimal(token, body),
    }
}

fn radix_integer(digits: &[u8], radix: u32) -> Result<Value> {
    let is_digit = |b: u8| char::from(b).is_digit(radix);
    let len = run(digits, is_digit);
    if len == 0 || len != digits.len() {
        return Err(invalid());
    }
    let mut n: i64 = 0;
    for d in digits.iter().filter_map(|&b| char::from(b).to_digit(radix)) {
        n = n
            .checked_mul(i64::from(radix))
            .and_then(|n| n.checked_add(i64::from(d)))
            .ok_or(Error::Corrupt("toml: integer out of range"))?;
    }
    Ok(Value::Int(n))
}

fn decimal(token: &[u8], body: &[u8]) -> Result<Value> {
    let digit = |b: u8| b.is_ascii_digit();
    let int = run(body, digit);
    if int == 0 {
        return Err(invalid());
    }
    if body[0] == b'0' && int > 1 {
        return Err(Error::Corrupt("toml: leading zero"));
    }
    let mut at = int;
    let mut float = false;
    if body.get(at) == Some(&b'.') {
        let fraction = run(&body[at + 1..], digit);
        if fraction == 0 {
            return Err(invalid());
        }
        at += 1 + fraction;
        float = true;
    }
    if matches!(body.get(at), Some(b'e' | b'E')) {
        at += 1;
        if matches!(body.get(at), Some(b'+' | b'-')) {
            at += 1;
        }
        let exponent = run(&body[at..], digit);
        if exponent == 0 {
            return Err(invalid());
        }
        at += exponent;
        float = true;
    }
    if at != body.len() {
        return Err(invalid());
    }
    let text: String = token
        .iter()
        .filter(|&&b| b != b'_')
        .map(|&b| char::from(b))
        .collect();
    if float {
        text.parse().map(Value::Float).map_err(|_| invalid())
    } else {
        // The grammar is checked, so a failure can only be the range.
        text.parse()
            .map(Value::Int)
            .map_err(|_| Error::Corrupt("toml: integer out of range"))
    }
}

/// The length of `digit (_? digit)*` at the start of `s`, 0 without a digit.
fn run(s: &[u8], digit: impl Fn(u8) -> bool) -> usize {
    let mut len = 0;
    while let Some(&b) = s.get(len) {
        if digit(b) {
            len += 1;
        } else if b == b'_' && len > 0 && s.get(len + 1).is_some_and(|&next| digit(next)) {
            len += 2;
        } else {
            break;
        }
    }
    len
}

fn invalid() -> Error {
    Error::Corrupt("toml: invalid number")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(s: &str) -> Result<Value> {
        number(s.as_bytes())
    }

    #[test]
    fn integers_in_every_base() {
        for (text, n) in [
            ("+99", 99),
            ("-17", -17),
            ("-0", 0),
            ("1_000", 1000),
            ("9223372036854775807", i64::MAX),
            ("-9223372036854775808", i64::MIN),
            ("0xDEAD_beef", 0xDEAD_BEEF),
            ("0x7FFFFFFFFFFFFFFF", i64::MAX),
            ("0o755", 0o755),
            ("0b1101", 0b1101),
            ("0x00ff", 255),
        ] {
            assert_eq!(num(text).unwrap(), Value::Int(n), "{text}");
        }
    }

    #[test]
    fn floats_and_specials() {
        for (text, x) in [
            ("1.5", 1.5),
            ("-0.01", -0.01),
            ("5e+22", 5e22),
            ("1e06", 1e6),
            ("-2E-2", -0.02),
            ("224_617.445_991", 224_617.445_991),
            ("0e0", 0.0),
            ("+inf", f64::INFINITY),
            ("-inf", f64::NEG_INFINITY),
        ] {
            assert_eq!(num(text).unwrap(), Value::Float(x), "{text}");
        }
        let Value::Float(neg_zero) = num("-0.0").unwrap() else {
            panic!("not a float");
        };
        assert!(neg_zero == 0.0 && neg_zero.is_sign_negative());
        for text in ["nan", "+nan", "-nan"] {
            let Value::Float(x) = num(text).unwrap() else {
                panic!("not a float");
            };
            assert!(x.is_nan() && x.is_sign_positive(), "{text}");
        }
    }

    #[test]
    fn bad_numbers_are_corrupt() {
        for text in [
            "", "+", "_1", "1_", "1__0", "1._5", "1.", ".5", "1.e5", "1e", "1e_5", "+0x1", "-0b1",
            "0x", "0x_1", "0X1", "0o8", "0b2", "1-2", "inf_", "nanx", "Inf", "NaN", "infinity",
            "1.5.3", "0x1.5",
        ] {
            assert!(
                matches!(num(text), Err(Error::Corrupt("toml: invalid number"))),
                "{text}: {:?}",
                num(text)
            );
        }
        for text in ["01", "-01", "00", "01.5", "0_1"] {
            assert!(
                matches!(num(text), Err(Error::Corrupt("toml: leading zero"))),
                "{text}"
            );
        }
        for text in [
            "9223372036854775808",
            "-9223372036854775809",
            "0x8000000000000000",
            "0o1000000000000000000000",
            "0b1111111111111111111111111111111111111111111111111111111111111111",
        ] {
            assert!(
                matches!(num(text), Err(Error::Corrupt("toml: integer out of range"))),
                "{text}"
            );
        }
    }
}
