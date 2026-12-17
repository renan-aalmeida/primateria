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
}
