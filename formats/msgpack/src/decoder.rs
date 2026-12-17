//! MessagePack decoder: one value, read recursively. Recursion depth is the
//! value's own depth, checked against `max_data_depth` before each container.

use primateria_core::{DecodeContext, Decoder, Error, Limits, Object, Result};

/// Every value this module builds owns its strings.
type Value = primateria_core::Value<'static>;

const END: Error = Error::Corrupt("msgpack: unexpected end of input");

/// Decodes one MessagePack value into `Object::Data`.
///
/// Errors: core's `check_input_len`, `check_data_depth` (each array or map)
/// and `check_data_nodes` (each value) ones;
/// `UnsupportedFeature("msgpack: extension types")`;
/// `UnsupportedFeature("msgpack: map key that is not a string")`;
/// `WouldLoseData("msgpack: integer outside 64-bit range")` for a uint64
/// above `i64::MAX`; `Corrupt("msgpack: ...")` for the reserved byte `0xc1`,
/// invalid UTF-8 in a `str`, a duplicate key, bytes after the value, or input
/// that ends early.
#[derive(Debug, Default, Clone, Copy)]
pub struct MsgpackDecoder;

impl Decoder for MsgpackDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let mut reader = Reader {
            input,
            pos: 0,
            limits,
            nodes: 0,
        };
        let value = reader.value(0)?;
        if reader.pos != input.len() {
            return Err(Error::Corrupt("msgpack: trailing bytes"));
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
    fn bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(len).ok_or(END)?;
        let bytes = self.input.get(self.pos..end).ok_or(END)?;
        self.pos = end;
        Ok(bytes)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.bytes(N)?.try_into().expect("N bytes"))
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    /// A length of `width` bytes, big-endian.
    fn len(&mut self, width: usize) -> Result<usize> {
        let mut len = 0usize;
        for &byte in self.bytes(width)? {
            len = (len << 8) | usize::from(byte);
        }
        Ok(len)
    }

    /// The value at nesting `depth` (0 at the top).
    fn value(&mut self, depth: u32) -> Result<Value> {
        self.nodes += 1;
        self.limits.check_data_nodes(self.nodes)?;
        let marker = self.u8()?;
        Ok(match marker {
            0x00..=0x7f => Value::Int(i64::from(marker)),
            0xe0..=0xff => Value::Int(i64::from(marker as i8)),
            0x80..=0x8f => self.map(usize::from(marker & 0x0f), depth)?,
            0x90..=0x9f => self.array_value(usize::from(marker & 0x0f), depth)?,
            0xa0..=0xbf => Value::String(self.string(usize::from(marker & 0x1f))?.into()),
            0xc0 => Value::Null,
            0xc1 => return Err(Error::Corrupt("msgpack: reserved byte 0xc1")),
            0xc2 => Value::Bool(false),
            0xc3 => Value::Bool(true),
            0xc4..=0xc6 => {
                let len = self.len(1 << (marker - 0xc4))?;
                Value::Bytes(self.bytes(len)?.to_vec())
            }
            0xc7..=0xc9 | 0xd4..=0xd8 => {
                return Err(Error::UnsupportedFeature("msgpack: extension types"))
            }
            0xca => Value::Float(f64::from(f32::from_be_bytes(self.array()?))),
            0xcb => Value::Float(f64::from_be_bytes(self.array()?)),
            0xcc => Value::Int(i64::from(self.u8()?)),
            0xcd => Value::Int(i64::from(u16::from_be_bytes(self.array()?))),
            0xce => Value::Int(i64::from(u32::from_be_bytes(self.array()?))),
            0xcf => Value::Int(
                i64::try_from(u64::from_be_bytes(self.array()?))
                    .map_err(|_| Error::WouldLoseData("msgpack: integer outside 64-bit range"))?,
            ),
            0xd0 => Value::Int(i64::from(self.u8()? as i8)),
            0xd1 => Value::Int(i64::from(i16::from_be_bytes(self.array()?))),
            0xd2 => Value::Int(i64::from(i32::from_be_bytes(self.array()?))),
            0xd3 => Value::Int(i64::from_be_bytes(self.array()?)),
            0xd9..=0xdb => {
                let len = self.len(1 << (marker - 0xd9))?;
                Value::String(self.string(len)?.into())
            }
            0xdc | 0xdd => {
                let len = self.len(2 << (marker - 0xdc))?;
                self.array_value(len, depth)?
            }
            0xde | 0xdf => {
                let len = self.len(2 << (marker - 0xde))?;
                self.map(len, depth)?
            }
        })
    }

    fn string(&mut self, len: usize) -> Result<String> {
        let bytes = self.bytes(len)?;
        let text =
            std::str::from_utf8(bytes).map_err(|_| Error::Corrupt("msgpack: invalid UTF-8"))?;
        Ok(text.to_owned())
    }

    /// Room for `len` items, but no more than the bytes left could hold: a
    /// hostile header must not reserve memory the input cannot fill.
    fn capacity(&self, len: usize) -> usize {
        len.min(self.input.len() - self.pos)
    }

    fn array_value(&mut self, len: usize, depth: u32) -> Result<Value> {
        self.limits.check_data_depth(depth + 1)?;
        let mut items = Vec::with_capacity(self.capacity(len));
        for _ in 0..len {
            items.push(self.value(depth + 1)?);
        }
        Ok(Value::Array(items))
    }

    fn map(&mut self, len: usize, depth: u32) -> Result<Value> {
        self.limits.check_data_depth(depth + 1)?;
        let mut entries = Vec::with_capacity(self.capacity(len));
        for _ in 0..len {
            let key = match self.value(depth + 1)? {
                Value::String(key) => key,
                _ => {
                    return Err(Error::UnsupportedFeature(
                        "msgpack: map key that is not a string",
                    ))
                }
            };
            entries.push((key, self.value(depth + 1)?));
        }
        if has_duplicate(&entries) {
            return Err(Error::Corrupt("msgpack: duplicate key"));
        }
        Ok(Value::Map(entries))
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
        let object = MsgpackDecoder.decode(input, &DecodeContext::new(limits))?;
        Ok(object.as_data().expect("data object").clone().into_owned())
    }

    fn decode(input: &[u8]) -> Result<Value> {
        decode_with(input, &Limits::default())
    }

    #[test]
    fn scalars_in_every_width() {
        let cases: &[(&[u8], Value)] = &[
            (b"\xc0", Value::Null),
            (b"\xc2", Value::Bool(false)),
            (b"\xc3", Value::Bool(true)),
            (b"\x00", Value::Int(0)),
            (b"\x7f", Value::Int(127)),
            (b"\xe0", Value::Int(-32)),
            (b"\xff", Value::Int(-1)),
            (b"\xcc\xff", Value::Int(255)),
            (b"\xcd\x01\x00", Value::Int(256)),
            (b"\xce\xff\xff\xff\xff", Value::Int(4_294_967_295)),
            (
                b"\xcf\x7f\xff\xff\xff\xff\xff\xff\xff",
                Value::Int(i64::MAX),
            ),
            (b"\xd0\x80", Value::Int(-128)),
            (b"\xd1\x80\x00", Value::Int(-32768)),
            (b"\xd2\x80\x00\x00\x00", Value::Int(i64::from(i32::MIN))),
            (
                b"\xd3\x80\x00\x00\x00\x00\x00\x00\x00",
                Value::Int(i64::MIN),
            ),
            (b"\xca\x3f\xc0\x00\x00", Value::Float(1.5)),
            (b"\xcb\x3f\xf8\x00\x00\x00\x00\x00\x00", Value::Float(1.5)),
            (b"\xa0", Value::String(String::new().into())),
            (b"\xa2\xc3\xa9", Value::String("é".into())),
            (b"\xd9\x01a", Value::String("a".into())),
            (b"\xda\x00\x01a", Value::String("a".into())),
            (b"\xdb\x00\x00\x00\x01a", Value::String("a".into())),
            (b"\xc4\x02\x00\xff", Value::Bytes(vec![0, 0xff])),
            (b"\xc5\x00\x01\x07", Value::Bytes(vec![7])),
            (b"\xc6\x00\x00\x00\x00", Value::Bytes(vec![])),
        ];
        for (input, expected) in cases {
            assert_eq!(&decode(input).unwrap(), expected, "{input:02x?}");
        }
    }

    #[test]
    fn containers_keep_order() {
        // {"compact": true, "schema": 0}, the example on msgpack.org.
        let input = b"\x82\xa7compact\xc3\xa6schema\x00";
        assert_eq!(
            decode(input).unwrap(),
            Value::Map(vec![
                ("compact".into(), Value::Bool(true)),
                ("schema".into(), Value::Int(0)),
            ])
        );
        assert_eq!(
            decode(b"\x92\x01\x91\x80").unwrap(),
            Value::Array(vec![Value::Int(1), Value::Array(vec![Value::Map(vec![])])])
        );
        assert_eq!(
            decode(b"\xdc\x00\x01\xc0").unwrap(),
            Value::Array(vec![Value::Null])
        );
        assert_eq!(
            decode(b"\xdf\x00\x00\x00\x01\xa1k\x01").unwrap(),
            Value::Map(vec![("k".into(), Value::Int(1))])
        );
    }

    #[test]
    fn errors() {
        let corrupt = |input: &[u8]| match decode(input) {
            Err(Error::Corrupt(message)) => message,
            other => panic!("{input:02x?}: {other:?}"),
        };
        assert_eq!(corrupt(b""), "msgpack: unexpected end of input");
        assert_eq!(corrupt(b"\x92\x01"), "msgpack: unexpected end of input");
        assert_eq!(corrupt(b"\xc1"), "msgpack: reserved byte 0xc1");
        assert_eq!(corrupt(b"\x01\x02"), "msgpack: trailing bytes");
        assert_eq!(corrupt(b"\xa1\xff"), "msgpack: invalid UTF-8");
        assert_eq!(corrupt(b"\x82\xa1a\x01\xa1a\x02"), "msgpack: duplicate key");
        // A header claiming 4 GiB of items on a 5-byte input.
        assert_eq!(
            corrupt(b"\xdd\xff\xff\xff\xff"),
            "msgpack: unexpected end of input"
        );
        assert!(matches!(
            decode(b"\xcf\x80\x00\x00\x00\x00\x00\x00\x00"),
            Err(Error::WouldLoseData(
                "msgpack: integer outside 64-bit range"
            ))
        ));
        assert!(matches!(
            decode(b"\x81\x01\x02"),
            Err(Error::UnsupportedFeature(
                "msgpack: map key that is not a string"
            ))
        ));
        for ext in [&b"\xd4\x01\x00"[..], b"\xd6\xff\0\0\0\0", b"\xc7\x00\x05"] {
            assert!(matches!(
                decode(ext),
                Err(Error::UnsupportedFeature("msgpack: extension types"))
            ));
        }
    }

    #[test]
    fn limits_hold() {
        let shallow = Limits {
            max_data_depth: 2,
            ..Limits::default()
        };
        assert!(decode_with(b"\x91\x90", &shallow).is_ok());
        assert!(matches!(
            decode_with(b"\x91\x91\x90", &shallow),
            Err(Error::LimitExceeded("data depth"))
        ));
        let few = Limits {
            max_data_nodes: 3,
            ..Limits::default()
        };
        assert!(decode_with(b"\x92\x01\x02", &few).is_ok());
        assert!(matches!(
            decode_with(b"\x93\x01\x02\x03", &few),
            Err(Error::LimitExceeded("data nodes"))
        ));
    }
}
