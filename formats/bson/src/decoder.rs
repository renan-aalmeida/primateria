//! BSON decoder: documents read recursively. Recursion depth is the value's
//! own depth, checked against `max_data_depth` before each document or array.

use std::borrow::Cow;

use primateria_core::{DecodeContext, Decoder, Error, Limits, Object, Result, Value};

use primateria_core::datetime;

const END: Error = Error::Corrupt("bson: unexpected end of input");

/// Decodes one BSON document into a map, or a run of documents into a list.
///
/// Errors: core's `check_input_len`, `check_data_depth` (each document or
/// array) and `check_data_nodes` (each value) ones;
/// `UnsupportedFeature("bson: ...")` for decimal128, regular expressions,
/// JavaScript code, DBPointer, min/max keys and datetimes outside years 0000
/// to 9999; `WouldLoseData("bson: timestamp past 63 bits")`;
/// `Corrupt("bson: ...")` for a length that does not match the content,
/// invalid UTF-8, a boolean other than 0 or 1, an unknown element type, a
/// duplicate key or input that ends early.
#[derive(Debug, Default, Clone, Copy)]
pub struct BsonDecoder;

impl Decoder for BsonDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let mut reader = Reader {
            input,
            pos: 0,
            limits,
            nodes: 0,
        };
        let mut documents = Vec::new();
        while reader.pos < input.len() {
            reader.count()?;
            documents.push(Value::Map(reader.map(1)?));
        }
        Ok(Object::Data(match documents.len() {
            1 => documents.pop().expect("one document"),
            _ => Value::Array(documents),
        }))
    }
}

struct Reader<'a, 'l> {
    input: &'a [u8],
    pos: usize,
    limits: &'l Limits,
    nodes: u64,
}

type Entries<'a> = Vec<(Cow<'a, str>, Value<'a>)>;

impl<'a> Reader<'a, '_> {
    fn count(&mut self) -> Result<()> {
        self.nodes += 1;
        self.limits.check_data_nodes(self.nodes)
    }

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

    /// An int32 length, which must not be negative.
    fn len(&mut self) -> Result<usize> {
        usize::try_from(i32::from_le_bytes(self.array()?))
            .map_err(|_| Error::Corrupt("bson: negative length"))
    }

    fn text(bytes: &'a [u8]) -> Result<Cow<'a, str>> {
        std::str::from_utf8(bytes)
            .map(Cow::Borrowed)
            .map_err(|_| Error::Corrupt("bson: invalid UTF-8"))
    }

    /// A key: UTF-8 up to a NUL.
    fn cstring(&mut self) -> Result<Cow<'a, str>> {
        let rest = &self.input[self.pos..];
        let len = rest.iter().position(|&b| b == 0).ok_or(END)?;
        self.pos += len + 1;
        Self::text(&rest[..len])
    }

    /// A string: an int32 length counting its NUL, the UTF-8, the NUL.
    fn string(&mut self) -> Result<Cow<'a, str>> {
        let len = self.len()?;
        let bytes = self.bytes(len)?;
        match bytes.split_last() {
            Some((0, text)) => Self::text(text),
            _ => Err(Error::Corrupt("bson: string without its NUL")),
        }
    }

    /// A document's elements, at nesting `depth`.
    fn document(&mut self, depth: u32) -> Result<Entries<'a>> {
        self.limits.check_data_depth(depth)?;
        let start = self.pos;
        let len = self.len()?;
        let end = start
            .checked_add(len)
            .filter(|&end| len >= 5 && end <= self.input.len())
            .ok_or(Error::Corrupt("bson: document length past the input"))?;
        let mut entries = Vec::new();
        loop {
            if self.pos >= end {
                return Err(Error::Corrupt("bson: element past its document"));
            }
            let kind = self.u8()?;
            if kind == 0 {
                break;
            }
            let key = self.cstring()?;
            self.count()?;
            let value = self.value(kind, depth)?;
            entries.push((key, value));
        }
        if self.pos != end {
            return Err(Error::Corrupt("bson: document length does not match"));
        }
        Ok(entries)
    }

    fn map(&mut self, depth: u32) -> Result<Entries<'a>> {
        let entries = self.document(depth)?;
        let mut keys: Vec<&str> = entries.iter().map(|(key, _)| &**key).collect();
        keys.sort_unstable();
        if keys.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(Error::Corrupt("bson: duplicate key"));
        }
        Ok(entries)
    }

    fn value(&mut self, kind: u8, depth: u32) -> Result<Value<'a>> {
        Ok(match kind {
            0x01 => Value::Float(f64::from_le_bytes(self.array()?)),
            // 0x0E, symbol, is a deprecated string.
            0x02 | 0x0E => Value::String(self.string()?),
            0x03 => Value::Map(self.map(depth + 1)?),
            // An array is a document keyed "0", "1", ...: the keys go.
            0x04 => Value::Array(
                self.document(depth + 1)?
                    .into_iter()
                    .map(|(_, value)| value)
                    .collect(),
            ),
            0x05 => {
                let len = self.len()?;
                let subtype = self.u8()?;
                let mut bytes = self.bytes(len)?;
                // The old binary subtype repeats the length inside.
                if subtype == 2 && bytes.len() >= 4 {
                    let inner = i32::from_le_bytes(bytes[..4].try_into().expect("4 bytes"));
                    if usize::try_from(inner).ok() == Some(bytes.len() - 4) {
                        bytes = &bytes[4..];
                    }
                }
                Value::Bytes(bytes.to_vec())
            }
            0x06 | 0x0A => Value::Null,
            0x07 => {
                let id = self.bytes(12)?;
                Value::String(Cow::Owned(id.iter().map(|b| format!("{b:02x}")).collect()))
            }
            0x08 => Value::Bool(match self.u8()? {
                0 => false,
                1 => true,
                _ => return Err(Error::Corrupt("bson: boolean other than 0 or 1")),
            }),
            0x09 => {
                let millis = i64::from_le_bytes(self.array()?);
                let text = datetime::from_millis(millis).ok_or(Error::UnsupportedFeature(
                    "bson: datetime outside years 0000 to 9999",
                ))?;
                Value::DateTime(Cow::Owned(text))
            }
            0x10 => Value::Int(i64::from(i32::from_le_bytes(self.array()?))),
            0x11 => Value::Int(
                i64::try_from(u64::from_le_bytes(self.array()?))
                    .map_err(|_| Error::WouldLoseData("bson: timestamp past 63 bits"))?,
            ),
            0x12 => Value::Int(i64::from_le_bytes(self.array()?)),
            0x13 => return Err(Error::UnsupportedFeature("bson: decimal128")),
            0x0B => return Err(Error::UnsupportedFeature("bson: regular expression")),
            0x0C => return Err(Error::UnsupportedFeature("bson: DBPointer")),
            0x0D | 0x0F => return Err(Error::UnsupportedFeature("bson: JavaScript code")),
            0x7F | 0xFF => return Err(Error::UnsupportedFeature("bson: min or max key")),
            _ => return Err(Error::Corrupt("bson: unknown element type")),
        })
    }
}
