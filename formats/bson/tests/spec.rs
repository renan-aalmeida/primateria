//! The examples of the BSON specification (<https://bsonspec.org/faq.html>),
//! a `mongodump`-style run of documents, and what the decoder refuses.

use std::borrow::Cow;

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Limits, Object, Probe, Value,
};
use primateria_format_bson::{BsonDecoder, BsonEncoder, BsonProbe};

const HELLO: &[u8] = b"\x16\x00\x00\x00\x02hello\x00\x06\x00\x00\x00world\x00\x00";
const AWESOME: &[u8] = b"\x31\x00\x00\x00\x04BSON\x00\x26\x00\x00\x00\x02\x30\x00\x08\x00\x00\x00awesome\x00\x01\x31\x00\x33\x33\x33\x33\x33\x33\x14\x40\x10\x32\x00\xc2\x07\x00\x00\x00\x00";

fn decode(input: &[u8]) -> Result<Value<'_>, Error> {
    BsonDecoder
        .decode(input, &DecodeContext::new(&Limits::default()))
        .map(|object| match object {
            Object::Data(value) => value,
            other => panic!("{other:?}"),
        })
}

fn encode(value: Value<'_>) -> Result<Vec<u8>, Error> {
    BsonEncoder.encode(&Object::Data(value), &EncodeOptions::default())
}

fn s(text: &str) -> Value<'_> {
    Value::String(Cow::Borrowed(text))
}

#[test]
fn spec_examples_decode_and_encode_byte_for_byte() {
    let hello = Value::Map(vec![("hello".into(), s("world"))]);
    assert_eq!(decode(HELLO).unwrap(), hello);
    assert_eq!(encode(hello).unwrap(), HELLO);
    let awesome = Value::Map(vec![(
        "BSON".into(),
        Value::Array(vec![s("awesome"), Value::Float(5.05), Value::Int(1986)]),
    )]);
    assert_eq!(decode(AWESOME).unwrap(), awesome);
    assert_eq!(encode(awesome).unwrap(), AWESOME);
}

/// Two documents as `mongodump` writes a collection, with an ObjectId, a
/// datetime, an int64, binary data, a nested document and null.
fn dump() -> Vec<u8> {
    let mut out = Vec::new();
    for (id, name, millis) in [(1u8, "Ana", 1_714_564_800_250i64), (2, "Bo", 0)] {
        let mut body = Vec::new();
        body.push(0x07);
        body.extend(b"_id\0");
        body.extend([0x66, 0x32, 0xab, 0xcd, 0, 0, 0, 0, 0, 0, 0, id]);
        body.push(0x02);
        body.extend(b"name\0");
        body.extend((name.len() as i32 + 1).to_le_bytes());
        body.extend(name.as_bytes());
        body.push(0);
        body.push(0x09);
        body.extend(b"at\0");
        body.extend(millis.to_le_bytes());
        body.push(0x12);
        body.extend(b"views\0");
        body.extend(5_000_000_000i64.to_le_bytes());
        body.push(0x05);
        body.extend(b"blob\0");
        body.extend(2i32.to_le_bytes());
        body.push(0);
        body.extend([0xde, 0xad]);
        body.push(0x03);
        body.extend(b"tags\0");
        body.extend(12i32.to_le_bytes());
        body.extend(b"\x0Aempty\0\0");
        body.push(0);
        out.extend((body.len() as i32 + 4).to_le_bytes());
        out.extend(body);
    }
    out
}

#[test]
fn a_dump_is_a_list_of_maps() {
    let input = dump();
    assert_eq!(BsonProbe.probe(&input), Confidence::Certain);
    let value = decode(&input).unwrap();
    let Value::Array(documents) = &value else {
        panic!("{value:?}")
    };
    assert_eq!(documents.len(), 2);
    let Value::Map(first) = &documents[0] else {
        panic!()
    };
    let expected = [
        ("_id", s("6632abcd0000000000000001")),
        ("name", s("Ana")),
        ("at", Value::DateTime("2024-05-01T12:00:00.250Z".into())),
        ("views", Value::Int(5_000_000_000)),
        ("blob", Value::Bytes(vec![0xde, 0xad])),
        ("tags", Value::Map(vec![("empty".into(), Value::Null)])),
    ];
    for ((key, value), (want_key, want)) in first.iter().zip(&expected) {
        assert_eq!((&**key, value), (*want_key, &want.clone()));
    }
    // Back to BSON and read again: the same value (the ObjectId stays text).
    let again = encode(value.clone()).unwrap();
    assert_eq!(decode(&again).unwrap(), value);
    assert_eq!(encode(Value::Array(Vec::new())).unwrap(), b"");
    assert_eq!(decode(b"").unwrap(), Value::Array(Vec::new()));
}

#[test]
fn refusals() {
    let corrupt = |input: &[u8]| match decode(input) {
        Err(Error::Corrupt(message)) => message,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        corrupt(&HELLO[..10]),
        "bson: document length past the input"
    );
    let mut long = HELLO.to_vec();
    long[0] = 0x17;
    long.push(0);
    assert_eq!(corrupt(&long), "bson: document length does not match");
    let duplicate = b"\x11\x00\x00\x00\x08a\x00\x01\x08a\x00\x00\x08b\x00\x01\x00";
    assert_eq!(corrupt(&duplicate[..]), "bson: duplicate key");
    assert_eq!(
        corrupt(b"\x09\x00\x00\x00\x08a\x00\x02\x00"),
        "bson: boolean other than 0 or 1"
    );
    let mut decimal = vec![0x18, 0, 0, 0, 0x13, b'd', 0];
    decimal.extend([0; 16]);
    decimal.push(0);
    assert!(matches!(
        decode(&decimal),
        Err(Error::UnsupportedFeature("bson: decimal128"))
    ));
    assert!(matches!(
        encode(Value::Int(1)),
        Err(Error::WouldLoseData(_))
    ));
    assert!(matches!(
        encode(Value::Map(vec![("a\0b".into(), Value::Null)])),
        Err(Error::UnsupportedFeature("bson: key containing NUL"))
    ));
}

#[test]
fn datetimes_without_a_zone_stay_text() {
    let value = Value::Map(vec![
        ("day".into(), Value::DateTime("1979-05-27".into())),
        (
            "at".into(),
            Value::DateTime("1979-05-27T07:32:00-03:00".into()),
        ),
    ]);
    let bytes = encode(value).unwrap();
    let back = decode(&bytes).unwrap();
    assert_eq!(
        back,
        Value::Map(vec![
            ("day".into(), s("1979-05-27")),
            ("at".into(), Value::DateTime("1979-05-27T10:32:00Z".into())),
        ])
    );
}

#[test]
fn probe() {
    assert_eq!(BsonProbe.probe(HELLO), Confidence::Certain);
    assert_eq!(BsonProbe.probe(AWESOME), Confidence::Certain);
    assert_eq!(BsonProbe.probe(&HELLO[..HELLO.len() - 1]), Confidence::No);
    assert_eq!(BsonProbe.probe(b"{\"hello\": \"world\"}"), Confidence::No);
    assert_eq!(BsonProbe.probe(b"\x89PNG\r\n\x1a\n"), Confidence::No);
    assert_eq!(BsonProbe.probe(b""), Confidence::No);
}
