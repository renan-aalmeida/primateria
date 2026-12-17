//! Property lists written by Python's `plistlib` (the fixtures), read in both
//! forms, and what the decoder refuses.

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Limits, Object, Probe, Value,
};
use primateria_format_plist::{PlistDecoder, PlistEncoder, PlistProbe};

const XML: &[u8] = include_bytes!("fixtures/plist-xml.plist");
const BINARY: &[u8] = include_bytes!("fixtures/plist-binary.plist");

fn decode(input: &[u8]) -> Result<Value<'_>, Error> {
    PlistDecoder
        .decode(input, &DecodeContext::new(&Limits::default()))
        .map(|object| match object {
            Object::Data(value) => value,
            other => panic!("{other:?}"),
        })
}

fn encode(value: &Value<'_>) -> Result<Vec<u8>, Error> {
    PlistEncoder.encode(&Object::Data(value.clone()), &EncodeOptions::default())
}

fn s(text: &str) -> Value<'static> {
    Value::String(text.to_owned().into())
}

/// What `mkplist.py` wrote, in order.
fn expected() -> Value<'static> {
    let map = |entries: Vec<(&str, Value<'static>)>| {
        Value::Map(
            entries
                .into_iter()
                .map(|(k, v)| (k.to_owned().into(), v))
                .collect(),
        )
    };
    map(vec![
        ("nome", s("Café & <pão>")),
        ("versão", Value::Int(3)),
        ("negativo", Value::Int(-42)),
        ("grande", Value::Int(1 << 62)),
        ("preço", Value::Float(12.5)),
        ("ativo", Value::Bool(true)),
        ("inativo", Value::Bool(false)),
        ("criado", Value::DateTime("2024-05-01T12:00:00Z".into())),
        ("bytes", Value::Bytes(vec![0, 1, 0xfe, 0xff])),
        (
            "lista",
            Value::Array(vec![
                Value::Int(1),
                s("dois"),
                Value::Array(vec![]),
                map(vec![]),
            ]),
        ),
        ("vazio", s("")),
        (
            "aninhado",
            map(vec![("a", map(vec![("b", Value::Array(vec![s("c")]))]))]),
        ),
    ])
}

#[test]
fn plistlib_xml_and_binary_decode_to_the_same_value() {
    assert_eq!(decode(XML).unwrap(), expected());
    assert_eq!(decode(BINARY).unwrap(), expected());
}

#[test]
fn encoding_reads_back() {
    let value = expected();
    let xml = encode(&value).unwrap();
    assert_eq!(decode(&xml).unwrap(), value);
    let text = String::from_utf8(xml).unwrap();
    assert!(text.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist"));
    assert!(text.contains("\t<key>bytes</key>\n\t<data>AAH+/w==</data>\n"));
    let odd = Value::Array(vec![
        Value::Float(f64::NAN),
        Value::Float(f64::NEG_INFINITY),
        s("a\r\nb"),
        Value::DateTime("2024-05-01T09:00:00-03:00".into()),
        Value::DateTime("2024-05-01T12:00:00.5Z".into()),
        Value::DateTime("2024-05-01".into()),
    ]);
    let bytes = encode(&odd).unwrap();
    let Value::Array(back) = decode(&bytes).unwrap() else {
        panic!()
    };
    assert!(matches!(back[0], Value::Float(f) if f.is_nan()));
    assert_eq!(back[1], Value::Float(f64::NEG_INFINITY));
    assert_eq!(back[2], s("a\r\nb"));
    assert_eq!(back[3], Value::DateTime("2024-05-01T12:00:00Z".into()));
    assert_eq!(back[4], s("2024-05-01T12:00:00.5Z"));
    assert_eq!(back[5], s("2024-05-01"));
}

#[test]
fn refusals() {
    assert!(matches!(
        encode(&Value::Null),
        Err(Error::WouldLoseData("plist: null"))
    ));
    assert!(matches!(
        encode(&s("bell\u{7}")),
        Err(Error::WouldLoseData(_))
    ));
    let corrupt = |input: &[u8]| match decode(input) {
        Err(Error::Corrupt(message)) => message,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        corrupt(b"<plist><dict><string>x</string></dict></plist>"),
        "plist: dict entry without a <key>"
    );
    assert_eq!(corrupt(b"<plist><blob/></plist>"), "plist: unknown element");
    assert_eq!(
        corrupt(b"<plist><true/><true/></plist>"),
        "plist: content after the value"
    );
    assert_eq!(
        corrupt(&BINARY[..BINARY.len() - 1]),
        "plist: invalid trailer"
    );
    // An array whose only item is itself.
    let mut cycle = b"bplist00\xA1\x00\x08".to_vec();
    cycle.extend([0; 6]);
    cycle.extend([1, 1]);
    cycle.extend(1u64.to_be_bytes());
    cycle.extend(0u64.to_be_bytes());
    cycle.extend(10u64.to_be_bytes());
    assert_eq!(corrupt(&cycle), "plist: object contains itself");
}

#[test]
fn probe() {
    assert_eq!(PlistProbe.probe(XML), Confidence::Certain);
    assert_eq!(PlistProbe.probe(BINARY), Confidence::Certain);
    assert_eq!(
        PlistProbe.probe(b"<plist version=\"1.0\"><true/></plist>"),
        Confidence::Certain
    );
    assert_eq!(
        PlistProbe.probe(b"<?xml version=\"1.0\"?><root/>"),
        Confidence::No
    );
    assert_eq!(PlistProbe.probe(b"<plistx/>"), Confidence::No);
}
