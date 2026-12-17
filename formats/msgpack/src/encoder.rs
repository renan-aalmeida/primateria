//! MessagePack encoder: every value in its smallest form, as Python's
//! `msgpack.packb(value, use_bin_type=True)` writes it.

use primateria_core::{EncodeOptions, Encoder, Error, Object, Result, Value};

#[derive(Debug, Default, Clone, Copy)]
pub struct MsgpackEncoder;

impl Encoder for MsgpackEncoder {
    /// Integers take the smallest type that holds them (positive ones the
    /// unsigned types), floats are float64, `String` and `DateTime` are `str`,
    /// `Bytes` is `bin`, and arrays and maps use the fix forms up to 15 items.
    ///
    /// `ClassMismatch` for a non-data `Object`;
    /// `WouldLoseData("msgpack: longer than 4 GiB")` for a string, byte string,
    /// array or map too long for a 32-bit length;
    /// `UnsupportedFeature("msgpack: unknown value kind")` for a `Value`
    /// variant added to core after this crate.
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
        Value::Null => out.push(0xc0),
        Value::Bool(false) => out.push(0xc2),
        Value::Bool(true) => out.push(0xc3),
        Value::Int(int) => write_int(out, *int),
        Value::Float(float) => {
            out.push(0xcb);
            out.extend(float.to_be_bytes());
        }
        Value::String(text) | Value::DateTime(text) => {
            bytes_header(out, text.len(), Some(0xa0), 0xd9)?;
            out.extend(text.as_bytes());
        }
        Value::Bytes(bytes) => {
            bytes_header(out, bytes.len(), None, 0xc4)?;
            out.extend(bytes);
        }
        Value::Array(items) => {
            container_header(out, items.len(), 0x90, 0xdc)?;
            for item in items {
                write(out, item)?;
            }
        }
        Value::Map(entries) => {
            container_header(out, entries.len(), 0x80, 0xde)?;
            for (key, item) in entries {
                bytes_header(out, key.len(), Some(0xa0), 0xd9)?;
                out.extend(key.as_bytes());
                write(out, item)?;
            }
        }
        _ => return Err(Error::UnsupportedFeature("msgpack: unknown value kind")),
    }
    Ok(())
}

fn write_int(out: &mut Vec<u8>, int: i64) {
    match int {
        0..=0x7f => out.push(int as u8),
        -32..=-1 => out.push(int as u8),
        0x80..=0xff => out.extend([0xcc, int as u8]),
        0x100..=0xffff => {
            out.push(0xcd);
            out.extend((int as u16).to_be_bytes());
        }
        0x1_0000..=0xffff_ffff => {
            out.push(0xce);
            out.extend((int as u32).to_be_bytes());
        }
        0x1_0000_0000.. => {
            out.push(0xcf);
            out.extend((int as u64).to_be_bytes());
        }
        -0x80..=-33 => out.extend([0xd0, int as u8]),
        -0x8000..=-0x81 => {
            out.push(0xd1);
            out.extend((int as i16).to_be_bytes());
        }
        -0x8000_0000..=-0x8001 => {
            out.push(0xd2);
            out.extend((int as i32).to_be_bytes());
        }
        _ => {
            out.push(0xd3);
            out.extend(int.to_be_bytes());
        }
    }
}

fn len32(len: usize) -> Result<u32> {
    u32::try_from(len).map_err(|_| Error::WouldLoseData("msgpack: longer than 4 GiB"))
}

/// `str` (with its fix form up to 31 bytes) and `bin` (without one): then
/// the 8, 16 and 32-bit length forms, starting at marker `wide`.
fn bytes_header(out: &mut Vec<u8>, len: usize, fix: Option<u8>, wide: u8) -> Result<()> {
    let len = len32(len)?;
    match (fix, len) {
        (Some(base), 0..=31) => out.push(base | len as u8),
        (_, 0..=0xff) => out.extend([wide, len as u8]),
        (_, 0..=0xffff) => {
            out.push(wide + 1);
            out.extend((len as u16).to_be_bytes());
        }
        _ => {
            out.push(wide + 2);
            out.extend(len.to_be_bytes());
        }
    }
    Ok(())
}

/// Arrays and maps: the fix form up to 15 items, then the 16 and 32-bit
/// length forms, starting at marker `wide`.
fn container_header(out: &mut Vec<u8>, len: usize, fix: u8, wide: u8) -> Result<()> {
    let len = len32(len)?;
    match len {
        0..=15 => out.push(fix | len as u8),
        16..=0xffff => {
            out.push(wide);
            out.extend((len as u16).to_be_bytes());
        }
        _ => {
            out.push(wide + 1);
            out.extend(len.to_be_bytes());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MsgpackDecoder;
    use primateria_core::{DecodeContext, Decoder, Limits};

    fn encode(value: &Value) -> Vec<u8> {
        MsgpackEncoder
            .encode(&Object::Data(value.clone()), &EncodeOptions::default())
            .unwrap()
    }

    fn decode(bytes: &[u8]) -> Value {
        let object = MsgpackDecoder
            .decode(bytes, &DecodeContext::new(&Limits::default()))
            .unwrap();
        object.as_data().unwrap().clone()
    }

    #[test]
    fn integers_take_the_smallest_type() {
        let cases: &[(i64, &[u8])] = &[
            (0, b"\x00"),
            (127, b"\x7f"),
            (128, b"\xcc\x80"),
            (255, b"\xcc\xff"),
            (256, b"\xcd\x01\x00"),
            (65535, b"\xcd\xff\xff"),
            (65536, b"\xce\x00\x01\x00\x00"),
            (4_294_967_296, b"\xcf\x00\x00\x00\x01\x00\x00\x00\x00"),
            (-1, b"\xff"),
            (-32, b"\xe0"),
            (-33, b"\xd0\xdf"),
            (-128, b"\xd0\x80"),
            (-129, b"\xd1\xff\x7f"),
            (-32768, b"\xd1\x80\x00"),
            (-32769, b"\xd2\xff\xff\x7f\xff"),
            (i64::from(i32::MIN), b"\xd2\x80\x00\x00\x00"),
            (
                i64::from(i32::MIN) - 1,
                b"\xd3\xff\xff\xff\xff\x7f\xff\xff\xff",
            ),
            (i64::MIN, b"\xd3\x80\x00\x00\x00\x00\x00\x00\x00"),
        ];
        for &(int, expected) in cases {
            assert_eq!(encode(&Value::Int(int)), expected, "{int}");
        }
    }

    #[test]
    fn lengths_take_the_smallest_form() {
        let text = |len: usize| Value::String("a".repeat(len).into());
        assert_eq!(encode(&text(0)), b"\xa0");
        assert_eq!(encode(&text(31))[0], 0xbf);
        assert_eq!(encode(&text(32))[..2], [0xd9, 32]);
        assert_eq!(encode(&text(256))[..3], [0xda, 1, 0]);
        assert_eq!(encode(&text(65536))[..5], [0xdb, 0, 1, 0, 0]);
        assert_eq!(encode(&Value::Bytes(vec![])), b"\xc4\x00");
        assert_eq!(encode(&Value::Bytes(vec![0; 256]))[..3], [0xc5, 1, 0]);
        let array = |len: usize| Value::Array(vec![Value::Null; len]);
        assert_eq!(encode(&array(15))[0], 0x9f);
        assert_eq!(encode(&array(16))[..3], [0xdc, 0, 16]);
        assert_eq!(encode(&array(65536))[..5], [0xdd, 0, 1, 0, 0]);
        let map = |len: usize| {
            Value::Map(
                (0..len)
                    .map(|i| (i.to_string().into(), Value::Null))
                    .collect(),
            )
        };
        assert_eq!(encode(&map(15))[0], 0x8f);
        assert_eq!(encode(&map(16))[..3], [0xde, 0, 16]);
    }

    #[test]
    fn the_msgpack_org_example() {
        let value = Value::Map(vec![
            ("compact".into(), Value::Bool(true)),
            ("schema".into(), Value::Int(0)),
        ]);
        assert_eq!(encode(&value), b"\x82\xa7compact\xc3\xa6schema\x00");
    }

    #[test]
    fn round_trips() {
        let value = Value::Array(vec![
            Value::Null,
            Value::Float(-0.1),
            Value::String("João 😀".into()),
            Value::Bytes(vec![0, 1, 255]),
            Value::Map(vec![("a".into(), Value::Array(vec![Value::Int(-1)]))]),
            Value::Int(i64::MAX),
        ]);
        assert_eq!(decode(&encode(&value)), value);
        // A DateTime comes back as the string it was written as.
        assert_eq!(
            decode(&encode(&Value::DateTime("1979-05-27".into()))),
            Value::String("1979-05-27".into())
        );
    }
}
