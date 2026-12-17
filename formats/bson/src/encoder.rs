//! BSON encoder: a map as one document, a list of maps as one document each.

use primateria_core::{EncodeOptions, Encoder, Error, Object, Result, Value};

use primateria_core::datetime;

#[derive(Debug, Default, Clone, Copy)]
pub struct BsonEncoder;

impl Encoder for BsonEncoder {
    /// Integers that fit 32 bits are int32, others int64; `Bytes` is binary
    /// subtype 0; a `DateTime` with a time zone and at most millisecond
    /// precision is a UTC datetime, another a string.
    ///
    /// `ClassMismatch` for a non-data `Object`;
    /// `WouldLoseData("bson: the top level must be a map or a list of maps")`;
    /// `UnsupportedFeature("bson: key containing NUL")`;
    /// `WouldLoseData("bson: document larger than 2 GiB")`;
    /// `UnsupportedFeature("bson: unknown value kind")` for a `Value` variant
    /// added to core after this crate.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        match obj.data()? {
            Value::Map(entries) => map(&mut out, entries)?,
            Value::Array(items) => {
                for item in items {
                    match item {
                        Value::Map(entries) => map(&mut out, entries)?,
                        _ => return Err(TOP_LEVEL),
                    }
                }
            }
            _ => return Err(TOP_LEVEL),
        }
        Ok(out)
    }
}

const TOP_LEVEL: Error =
    Error::WouldLoseData("bson: the top level must be a map or a list of maps");

type Entries<'v> = [(std::borrow::Cow<'v, str>, Value<'v>)];

fn map(out: &mut Vec<u8>, entries: &Entries<'_>) -> Result<()> {
    document(out, |out| {
        for (key, value) in entries {
            element(out, key, value)?;
        }
        Ok(())
    })
}

/// A document: its int32 length, what `body` writes, a NUL.
fn document(out: &mut Vec<u8>, body: impl FnOnce(&mut Vec<u8>) -> Result<()>) -> Result<()> {
    let start = out.len();
    out.extend([0; 4]);
    body(out)?;
    out.push(0);
    let len = i32::try_from(out.len() - start)
        .map_err(|_| Error::WouldLoseData("bson: document larger than 2 GiB"))?;
    out[start..start + 4].copy_from_slice(&len.to_le_bytes());
    Ok(())
}

fn element(out: &mut Vec<u8>, key: &str, value: &Value<'_>) -> Result<()> {
    if key.contains('\0') {
        return Err(Error::UnsupportedFeature("bson: key containing NUL"));
    }
    let kind_at = out.len();
    out.push(0);
    out.extend(key.as_bytes());
    out.push(0);
    out[kind_at] = match value {
        Value::Null => 0x0A,
        Value::Bool(b) => {
            out.push(u8::from(*b));
            0x08
        }
        Value::Int(int) => match i32::try_from(*int) {
            Ok(small) => {
                out.extend(small.to_le_bytes());
                0x10
            }
            Err(_) => {
                out.extend(int.to_le_bytes());
                0x12
            }
        },
        Value::Float(float) => {
            out.extend(float.to_le_bytes());
            0x01
        }
        Value::DateTime(text) => match datetime::to_millis(text) {
            Some(millis) => {
                out.extend(millis.to_le_bytes());
                0x09
            }
            None => string(out, text)?,
        },
        Value::String(text) => string(out, text)?,
        Value::Bytes(bytes) => {
            let len = i32::try_from(bytes.len())
                .map_err(|_| Error::WouldLoseData("bson: document larger than 2 GiB"))?;
            out.extend(len.to_le_bytes());
            out.push(0);
            out.extend(bytes);
            0x05
        }
        Value::Array(items) => {
            document(out, |out| {
                for (index, item) in items.iter().enumerate() {
                    element(out, &index.to_string(), item)?;
                }
                Ok(())
            })?;
            0x04
        }
        Value::Map(entries) => {
            map(out, entries)?;
            0x03
        }
        _ => return Err(Error::UnsupportedFeature("bson: unknown value kind")),
    };
    Ok(())
}

/// A string element's value; its type byte.
fn string(out: &mut Vec<u8>, text: &str) -> Result<u8> {
    let len = i32::try_from(text.len() + 1)
        .map_err(|_| Error::WouldLoseData("bson: document larger than 2 GiB"))?;
    out.extend(len.to_le_bytes());
    out.extend(text.as_bytes());
    out.push(0);
    Ok(0x02)
}
