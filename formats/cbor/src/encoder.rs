//! CBOR encoder: definite lengths in their shortest form (RFC 8949 section
//! 4.2.1 for integers and lengths), every float as a double.

use primateria_core::{EncodeOptions, Encoder, Error, Object, Result, Value};

use crate::datetime::is_date_time;

#[derive(Debug, Default, Clone, Copy)]
pub struct CborEncoder;

impl Encoder for CborEncoder {
    /// Integers are major type 0 or 1, floats a double (`fb`), `String` a
    /// text string, `Bytes` a byte string, arrays and maps definite length.
    /// A `DateTime` is tag 0 when it is a full RFC 3339 date-time with an
    /// offset, else a text string (TOML's local dates and times).
    ///
    /// `ClassMismatch` for a non-data `Object`;
    /// `UnsupportedFeature("cbor: unknown value kind")` for a `Value` variant
    /// added to core after this crate.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        // Recursion depth is the value's own depth, which decoders bound by
        // `max_data_depth`.
        write(&mut out, obj.data()?)?;
        Ok(out)
    }
}

fn write(out: &mut Vec<u8>, value: &Value) -> Result<()> {
    match value {
        Value::Null => out.push(0xf6),
        Value::Bool(false) => out.push(0xf4),
        Value::Bool(true) => out.push(0xf5),
        Value::Int(int) if *int >= 0 => head(out, 0, *int as u64),
        // -1 - n, which is `!n` in two's complement.
        Value::Int(int) => head(out, 1, !*int as u64),
        Value::Float(float) => {
            out.push(0xfb);
            out.extend(float.to_be_bytes());
        }
        Value::DateTime(text) if is_date_time(text) => {
            head(out, 6, 0);
            write_text(out, text);
        }
        Value::String(text) | Value::DateTime(text) => write_text(out, text),
        Value::Bytes(bytes) => {
            head(out, 2, bytes.len() as u64);
            out.extend(bytes);
        }
        Value::Array(items) => {
            head(out, 4, items.len() as u64);
            for item in items {
                write(out, item)?;
            }
        }
        Value::Map(entries) => {
            head(out, 5, entries.len() as u64);
            for (key, item) in entries {
                write_text(out, key);
                write(out, item)?;
            }
        }
        _ => return Err(Error::UnsupportedFeature("cbor: unknown value kind")),
    }
    Ok(())
}

fn write_text(out: &mut Vec<u8>, text: &str) {
    head(out, 3, text.len() as u64);
    out.extend(text.as_bytes());
}

/// The initial byte and argument, in the shortest form.
fn head(out: &mut Vec<u8>, major: u8, argument: u64) {
    let major = major << 5;
    match argument {
        0..=23 => out.push(major | argument as u8),
        24..=0xff => out.extend([major | 24, argument as u8]),
        0x100..=0xffff => {
            out.push(major | 25);
            out.extend((argument as u16).to_be_bytes());
        }
        0x1_0000..=0xffff_ffff => {
            out.push(major | 26);
            out.extend((argument as u32).to_be_bytes());
        }
        _ => {
            out.push(major | 27);
            out.extend(argument.to_be_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CborDecoder;
    use primateria_core::{DecodeContext, Decoder, Limits};

    fn encode(value: &Value) -> String {
        let bytes = CborEncoder
            .encode(&Object::Data(value.clone()), &EncodeOptions::default())
            .unwrap();
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn decode(bytes: &[u8]) -> Value {
        let object = CborDecoder
            .decode(bytes, &DecodeContext::new(&Limits::default()))
            .unwrap();
        object.as_data().unwrap().clone()
    }

    /// RFC 8949 appendix A, for everything but floats, which are doubles here.
    #[test]
    fn rfc_8949_examples() {
        let cases = [
            (Value::Int(0), "00"),
            (Value::Int(23), "17"),
            (Value::Int(24), "1818"),
            (Value::Int(1000), "1903e8"),
            (Value::Int(1_000_000), "1a000f4240"),
            (Value::Int(1_000_000_000_000), "1b000000e8d4a51000"),
            (Value::Int(-1), "20"),
            (Value::Int(-100), "3863"),
            (Value::Int(-1000), "3903e7"),
            (Value::Int(i64::MIN), "3b7fffffffffffffff"),
            (Value::Float(1.1), "fb3ff199999999999a"),
            (Value::Float(-4.1), "fbc010666666666666"),
            (Value::Bool(false), "f4"),
            (Value::Null, "f6"),
            (
                Value::DateTime("2013-03-21T20:04:00Z".into()),
                "c074323031332d30332d32315432303a30343a30305a",
            ),
            (Value::Bytes(vec![1, 2, 3, 4]), "4401020304"),
            (Value::String("IETF".into()), "6449455446"),
            (Value::String("水".into()), "63e6b0b4"),
            (
                Value::Array(vec![
                    Value::Int(1),
                    Value::Array(vec![Value::Int(2), Value::Int(3)]),
                ]),
                "8201820203",
            ),
            (
                Value::Map(vec![
                    ("a".into(), Value::Int(1)),
                    ("b".into(), Value::Array(vec![Value::Int(2), Value::Int(3)])),
                ]),
                "a26161016162820203",
            ),
        ];
        for (value, expected) in cases {
            assert_eq!(encode(&value), expected, "{value:?}");
        }
        assert_eq!(&encode(&Value::Array(vec![Value::Null; 25]))[..4], "9819");
    }

    #[test]
    fn local_datetimes_are_text() {
        assert_eq!(
            encode(&Value::DateTime("1979-05-27".into())),
            "6a313937392d30352d3237"
        );
    }

    #[test]
    fn round_trips() {
        let value = Value::Array(vec![
            Value::Null,
            Value::Float(-0.1),
            Value::String("João 😀".into()),
            Value::Bytes(vec![0, 1, 255]),
            Value::DateTime("1979-05-27T07:32:00-08:00".into()),
            Value::Map(vec![("a".into(), Value::Array(vec![Value::Int(-1)]))]),
            Value::Int(i64::MAX),
            Value::Int(i64::MIN),
        ]);
        let hex = encode(&value);
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
            .collect();
        assert_eq!(decode(&bytes), value);
    }
}
