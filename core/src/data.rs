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
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(Cow<'a, str>),
    DateTime(Cow<'a, str>),
    Array(Vec<Value<'a>>),
    Map(Vec<(Cow<'a, str>, Value<'a>)>),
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
