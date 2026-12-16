/// A structured-data value (JSON, YAML, TOML, CSV, XML, MessagePack, CBOR).
///
/// `Map` keeps source order and its keys are unique: decoders reject
/// duplicates. `DateTime` holds RFC 3339 text (TOML datetimes). `Bytes` is
/// binary data (MessagePack `bin`, CBOR byte strings); text formats refuse it
/// with `WouldLoseData`.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    DateTime(String),
    Array(Vec<Value>),
    Map(Vec<(String, Value)>),
    Bytes(Vec<u8>),
}
