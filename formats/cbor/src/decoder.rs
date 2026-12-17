//! CBOR decoder: one data item, read recursively. Recursion depth is the
//! item's own depth, checked against `max_data_depth` before each container
//! and tag.

use primateria_core::{DecodeContext, Decoder, Error, Limits, Object, Result};

use crate::datetime::is_date_time;

/// Every value this module builds owns its strings.
type Value = primateria_core::Value<'static>;

const END: Error = Error::Corrupt("cbor: unexpected end of input");
const BREAK: u8 = 0xff;

/// Decodes one CBOR data item into `Object::Data`.
///
/// Errors: core's `check_input_len`, `check_data_depth` (each array, map or
/// tag) and `check_data_nodes` (each item) ones; `UnsupportedFeature` for
/// `"cbor: tags"` other than 0 and 55799, `"cbor: undefined"`,
/// `"cbor: simple values"` and `"cbor: map key that is not a text string"`;
/// `WouldLoseData("cbor: integer outside 64-bit range")`;
/// `Corrupt("cbor: ...")` for reserved additional information, a misplaced
/// break, a bad indefinite-length chunk, invalid UTF-8, tag 0 on anything but
/// an RFC 3339 date-time, a duplicate key, bytes after the item, or input
/// that ends early.
#[derive(Debug, Default, Clone, Copy)]
pub struct CborDecoder;

impl Decoder for CborDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let mut reader = Reader {
            input,
            pos: 0,
            limits,
            nodes: 0,
        };
        let value = reader.item(0)?;
        if reader.pos != input.len() {
            return Err(Error::Corrupt("cbor: trailing bytes"));
        }
        Ok(Object::Data(value))
    }
}

struct Reader<'a> {
    input: &'a [u8],
    pos: usize,
    limits: &'a Limits,
    nodes: u64,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, len: u64) -> Result<&'a [u8]> {
        let len = usize::try_from(len).map_err(|_| END)?;
        let end = self.pos.checked_add(len).ok_or(END)?;
        let bytes = self.input.get(self.pos..end).ok_or(END)?;
        self.pos = end;
        Ok(bytes)
    }

    fn peek_break(&mut self) -> bool {
        let found = self.input.get(self.pos) == Some(&BREAK);
        self.pos += usize::from(found);
        found
    }

    /// The initial byte's major type and argument; `None` as the argument for
    /// an indefinite length (additional information 31).
    fn head(&mut self) -> Result<(u8, Option<u64>, u8)> {
        let initial = *self.input.get(self.pos).ok_or(END)?;
        self.pos += 1;
        let info = initial & 0x1f;
        let argument = match info {
            0..=23 => Some(u64::from(info)),
            24..=27 => Some(
                self.bytes(1 << (info - 24))?
                    .iter()
                    .fold(0, |n, &b| (n << 8) | u64::from(b)),
            ),
            28..=30 => return Err(Error::Corrupt("cbor: reserved additional information")),
            _ => None,
        };
        Ok((initial >> 5, argument, info))
    }

    /// The item at nesting `depth` (0 at the top).
    fn item(&mut self, depth: u32) -> Result<Value> {
        self.nodes += 1;
        self.limits.check_data_nodes(self.nodes)?;
        let (major, argument, info) = self.head()?;
        Ok(match (major, argument) {
            (0, Some(n)) => Value::Int(i64::try_from(n).map_err(|_| OUT_OF_RANGE)?),
            // -1 - n, which is `!n` in two's complement.
            (1, Some(n)) => Value::Int(!i64::try_from(n).map_err(|_| OUT_OF_RANGE)?),
            (2, length) => Value::Bytes(self.string(2, length)?),
            (3, length) => Value::String(text(self.string(3, length)?)?.into()),
            (4, length) => {
                self.limits.check_data_depth(depth + 1)?;
                let mut items = Vec::with_capacity(self.capacity(length));
                self.each(length, |reader| {
                    items.push(reader.item(depth + 1)?);
                    Ok(())
                })?;
                Value::Array(items)
            }
            (5, length) => {
                self.limits.check_data_depth(depth + 1)?;
                let mut entries = Vec::with_capacity(self.capacity(length));
                self.each(length, |reader| {
                    let Value::String(key) = reader.item(depth + 1)? else {
                        return Err(Error::UnsupportedFeature(
                            "cbor: map key that is not a text string",
                        ));
                    };
                    entries.push((key, reader.item(depth + 1)?));
                    Ok(())
                })?;
                if has_duplicate(&entries) {
                    return Err(Error::Corrupt("cbor: duplicate key"));
                }
                Value::Map(entries)
            }
            (6, Some(tag)) => {
                self.limits.check_data_depth(depth + 1)?;
                self.nodes -= 1; // The tag and its content are one value.
                match (tag, self.item(depth + 1)?) {
                    (0, Value::String(text)) if is_date_time(&text) => Value::DateTime(text),
                    (0, _) => {
                        return Err(Error::Corrupt("cbor: tag 0 needs an RFC 3339 date-time"))
                    }
                    (55799, content) => content,
                    _ => return Err(Error::UnsupportedFeature("cbor: tags")),
                }
            }
            (7, Some(n)) => match info {
                20 => Value::Bool(false),
                21 => Value::Bool(true),
                22 => Value::Null,
                23 => return Err(Error::UnsupportedFeature("cbor: undefined")),
                25 => Value::Float(half(n as u16)),
                26 => Value::Float(f64::from(f32::from_bits(n as u32))),
                27 => Value::Float(f64::from_bits(n)),
                _ => return Err(Error::UnsupportedFeature("cbor: simple values")),
            },
            (7, None) => return Err(Error::Corrupt("cbor: unexpected break")),
            _ => return Err(Error::Corrupt("cbor: indefinite length on a number or tag")),
        })
    }

    /// Room for `length` items, but no more than the bytes left could hold.
    fn capacity(&self, length: Option<u64>) -> usize {
        let left = self.input.len() - self.pos;
        length.map_or(0, |n| usize::try_from(n).unwrap_or(usize::MAX).min(left))
    }

    /// Runs `read` once per item of a definite `length`, or until the break
    /// of an indefinite one.
    fn each(
        &mut self,
        length: Option<u64>,
        mut read: impl FnMut(&mut Self) -> Result<()>,
    ) -> Result<()> {
        match length {
            Some(n) => (0..n).try_for_each(|_| read(self)),
            None => {
                while !self.peek_break() {
                    if self.pos == self.input.len() {
                        return Err(END);
                    }
                    read(self)?;
                }
                Ok(())
            }
        }
    }

    /// A byte (major 2) or text (major 3) string; an indefinite one is the
    /// concatenation of definite chunks of the same major type.
    fn string(&mut self, major: u8, length: Option<u64>) -> Result<Vec<u8>> {
        if let Some(len) = length {
            return Ok(self.bytes(len)?.to_vec());
        }
        let mut out = Vec::new();
        while !self.peek_break() {
            match self.head()? {
                (chunk, Some(len), _) if chunk == major => {
                    let bytes = self.bytes(len)?;
                    if major == 3 {
                        text(bytes.to_vec())?;
                    }
                    out.extend_from_slice(bytes);
                }
                _ => return Err(Error::Corrupt("cbor: bad indefinite-length chunk")),
            }
        }
        Ok(out)
    }
}

const OUT_OF_RANGE: Error = Error::WouldLoseData("cbor: integer outside 64-bit range");

fn text(bytes: Vec<u8>) -> Result<String> {
    String::from_utf8(bytes).map_err(|_| Error::Corrupt("cbor: invalid UTF-8"))
}

/// A half-precision float (RFC 8949 appendix D).
fn half(bits: u16) -> f64 {
    let exponent = i32::from((bits >> 10) & 0x1f);
    let mantissa = f64::from(bits & 0x3ff);
    let magnitude = match exponent {
        0 => mantissa * 2f64.powi(-24),
        31 if mantissa == 0.0 => f64::INFINITY,
        31 => f64::NAN,
        _ => (mantissa + 1024.0) * 2f64.powi(exponent - 25),
    };
    if bits & 0x8000 != 0 {
        -magnitude
    } else {
        magnitude
    }
}

fn has_duplicate(entries: &[(std::borrow::Cow<'static, str>, Value)]) -> bool {
    if entries.len() < 2 {
        return false;
    }
    let mut keys: Vec<&str> = entries.iter().map(|(key, _)| &**key).collect();
    keys.sort_unstable();
    keys.windows(2).any(|pair| pair[0] == pair[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_with(input: &[u8], limits: &Limits) -> Result<Value> {
        let object = CborDecoder.decode(input, &DecodeContext::new(limits))?;
        Ok(object.as_data().expect("data object").clone().into_owned())
    }

    fn decode(input: &[u8]) -> Result<Value> {
        decode_with(input, &Limits::default())
    }

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
            .collect()
    }

    fn s(text: &str) -> Value {
        Value::String(text.to_owned().into())
    }

    /// RFC 8949 appendix A, the examples `Value` can hold.
    #[test]
    fn rfc_8949_examples() {
        let ints = (1..=25).map(Value::Int).collect::<Vec<_>>();
        let cases = [
            ("00", Value::Int(0)),
            ("01", Value::Int(1)),
            ("0a", Value::Int(10)),
            ("17", Value::Int(23)),
            ("1818", Value::Int(24)),
            ("1819", Value::Int(25)),
            ("1864", Value::Int(100)),
            ("1903e8", Value::Int(1000)),
            ("1a000f4240", Value::Int(1_000_000)),
            ("1b000000e8d4a51000", Value::Int(1_000_000_000_000)),
            ("20", Value::Int(-1)),
            ("29", Value::Int(-10)),
            ("3863", Value::Int(-100)),
            ("3903e7", Value::Int(-1000)),
            ("f90000", Value::Float(0.0)),
            ("f93c00", Value::Float(1.0)),
            ("fb3ff199999999999a", Value::Float(1.1)),
            ("f93e00", Value::Float(1.5)),
            ("f97bff", Value::Float(65504.0)),
            ("fa47c35000", Value::Float(100000.0)),
            ("fa7f7fffff", Value::Float(3.4028234663852886e38)),
            ("fb7e37e43c8800759c", Value::Float(1.0e300)),
            ("f90001", Value::Float(5.960464477539063e-8)),
            ("f90400", Value::Float(0.00006103515625)),
            ("f9c400", Value::Float(-4.0)),
            ("fbc010666666666666", Value::Float(-4.1)),
            ("f97c00", Value::Float(f64::INFINITY)),
            ("f9fc00", Value::Float(f64::NEG_INFINITY)),
            ("f4", Value::Bool(false)),
            ("f5", Value::Bool(true)),
            ("f6", Value::Null),
            (
                "c074323031332d30332d32315432303a30343a30305a",
                Value::DateTime("2013-03-21T20:04:00Z".into()),
            ),
            ("40", Value::Bytes(vec![])),
            ("4401020304", Value::Bytes(vec![1, 2, 3, 4])),
            ("60", s("")),
            ("6161", s("a")),
            ("6449455446", s("IETF")),
            ("62225c", s("\"\\")),
            ("62c3bc", s("ü")),
            ("63e6b0b4", s("水")),
            ("64f0908591", s("𐅑")),
            ("80", Value::Array(vec![])),
            (
                "83010203",
                Value::Array(vec![Value::Int(1), Value::Int(2), Value::Int(3)]),
            ),
            (
                "8301820203820405",
                Value::Array(vec![
                    Value::Int(1),
                    Value::Array(vec![Value::Int(2), Value::Int(3)]),
                    Value::Array(vec![Value::Int(4), Value::Int(5)]),
                ]),
            ),
            (
                "98190102030405060708090a0b0c0d0e0f101112131415161718181819",
                Value::Array(ints),
            ),
            ("a0", Value::Map(vec![])),
            (
                "a26161016162820203",
                Value::Map(vec![
                    ("a".into(), Value::Int(1)),
                    ("b".into(), Value::Array(vec![Value::Int(2), Value::Int(3)])),
                ]),
            ),
            (
                "826161a161626163",
                Value::Array(vec![s("a"), Value::Map(vec![("b".into(), s("c"))])]),
            ),
            ("5f42010243030405ff", Value::Bytes(vec![1, 2, 3, 4, 5])),
            ("7f657374726561646d696e67ff", s("streaming")),
            ("9fff", Value::Array(vec![])),
            (
                "9f018202039f0405ffff",
                Value::Array(vec![
                    Value::Int(1),
                    Value::Array(vec![Value::Int(2), Value::Int(3)]),
                    Value::Array(vec![Value::Int(4), Value::Int(5)]),
                ]),
            ),
            (
                "bf6346756ef563416d7421ff",
                Value::Map(vec![
                    ("Fun".into(), Value::Bool(true)),
                    ("Amt".into(), Value::Int(-2)),
                ]),
            ),
            ("d9d9f763494554", s("IET")),
        ];
        for (input, expected) in cases {
            assert_eq!(decode(&hex(input)).unwrap(), expected, "{input}");
        }
        // -0.0 and NaN do not compare equal: check their bits.
        let Value::Float(minus_zero) = decode(&hex("f98000")).unwrap() else {
            panic!()
        };
        assert!(minus_zero == 0.0 && minus_zero.is_sign_negative());
        assert!(matches!(decode(&hex("f97e00")).unwrap(), Value::Float(x) if x.is_nan()));
    }

    #[test]
    fn what_value_cannot_hold() {
        let unsupported = |input: &str| match decode(&hex(input)) {
            Err(Error::UnsupportedFeature(message)) => message,
            other => panic!("{input}: {other:?}"),
        };
        assert_eq!(unsupported("c11a514b67b0"), "cbor: tags");
        assert_eq!(unsupported("f7"), "cbor: undefined");
        assert_eq!(unsupported("f0"), "cbor: simple values");
        assert_eq!(unsupported("f8ff"), "cbor: simple values");
        assert_eq!(
            unsupported("a201020304"),
            "cbor: map key that is not a text string"
        );
        for input in [
            "1bffffffffffffffff",
            "3bffffffffffffffff",
            "1b8000000000000000",
        ] {
            assert!(matches!(
                decode(&hex(input)),
                Err(Error::WouldLoseData("cbor: integer outside 64-bit range"))
            ));
        }
        assert_eq!(
            decode(&hex("3b7fffffffffffffff")).unwrap(),
            Value::Int(i64::MIN)
        );
    }

    #[test]
    fn malformed_input_is_corrupt() {
        let cases = [
            ("", "cbor: unexpected end of input"),
            ("1a0000", "cbor: unexpected end of input"),
            ("83010203ff", "cbor: trailing bytes"),
            ("1c", "cbor: reserved additional information"),
            ("ff", "cbor: unexpected break"),
            ("9f01", "cbor: unexpected end of input"),
            ("1f", "cbor: indefinite length on a number or tag"),
            ("5f6161ff", "cbor: bad indefinite-length chunk"),
            ("7f5f40ffff", "cbor: bad indefinite-length chunk"),
            ("62c3", "cbor: unexpected end of input"),
            ("61ff", "cbor: invalid UTF-8"),
            ("7f61c361bcff", "cbor: invalid UTF-8"),
            ("a2616101616102", "cbor: duplicate key"),
            ("c06161", "cbor: tag 0 needs an RFC 3339 date-time"),
            ("c001", "cbor: tag 0 needs an RFC 3339 date-time"),
            // A header claiming 2^32 items on a 5-byte input.
            ("9affffffff", "cbor: unexpected end of input"),
        ];
        for (input, message) in cases {
            match decode(&hex(input)) {
                Err(Error::Corrupt(got)) => assert_eq!(got, message, "{input}"),
                other => panic!("{input}: {other:?}"),
            }
        }
    }

    #[test]
    fn limits_hold() {
        let shallow = Limits {
            max_data_depth: 2,
            ..Limits::default()
        };
        assert!(decode_with(&hex("8180"), &shallow).is_ok());
        assert!(matches!(
            decode_with(&hex("818180"), &shallow),
            Err(Error::LimitExceeded("data depth"))
        ));
        let few = Limits {
            max_data_nodes: 3,
            ..Limits::default()
        };
        assert!(decode_with(&hex("820102"), &few).is_ok());
        assert!(decode_with(&hex("d9d9f7820102"), &few).is_ok());
        assert!(matches!(
            decode_with(&hex("83010203"), &few),
            Err(Error::LimitExceeded("data nodes"))
        ));
    }
}
