//! `configparser.ini` decodes as Python 3.13's `configparser` reads it
//! (`allow_no_value=True`, `strict=False`, no interpolation, case kept, its
//! top-level keys read under a stand-in section); encoder output reads back
//! the same in both.

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Limits, Object, Probe, Value,
};
use primateria_format_ini::{IniDecoder, IniEncoder, IniProbe};

const SAMPLE: &[u8] = include_bytes!("configparser.ini");

fn decode(input: &[u8]) -> Result<Value<'_>, Error> {
    match IniDecoder.decode(input, &DecodeContext::new(&Limits::default()))? {
        Object::Data(value) => Ok(value),
        other => panic!("{other:?}"),
    }
}

fn encode(value: Value<'_>) -> Result<Vec<u8>, Error> {
    IniEncoder.encode(&Object::Data(value), &EncodeOptions::default())
}

fn s(text: &str) -> Value<'static> {
    Value::String(text.to_owned().into())
}

fn map(entries: Vec<(&str, Value<'static>)>) -> Value<'static> {
    Value::Map(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_owned().into(), v))
            .collect(),
    )
}

fn sample() -> Value<'static> {
    map(vec![
        ("root", s("top level")),
        (
            "mysqld",
            map(vec![
                ("port", s("3306")),
                ("skip-networking", Value::Null),
                ("datadir", s("C:\\\\data\\\\mysql")),
                ("url", s("http://x.example/?a=1;b=2 # not a comment")),
                ("user", s("João")),
            ]),
        ),
        (
            "paths",
            map(vec![
                ("long", s("first line\nsecond line\nthird")),
                ("empty", s("")),
            ]),
        ),
    ])
}

#[test]
fn reads_like_configparser() {
    assert_eq!(decode(SAMPLE).unwrap(), sample());
}

#[test]
fn utf16_with_a_bom_reads_too() {
    let mut utf16 = vec![0xFF, 0xFE];
    for unit in std::str::from_utf8(SAMPLE).unwrap().encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    assert_eq!(decode(&utf16).unwrap(), sample());
}

#[test]
fn round_trips() {
    let ini = encode(sample()).unwrap();
    assert_eq!(decode(&ini).unwrap(), sample());
    // Other scalars become their text.
    let typed = map(vec![(
        "s",
        map(vec![("n", Value::Int(3)), ("b", Value::Bool(true))]),
    )]);
    assert_eq!(
        String::from_utf8(encode(typed).unwrap()).unwrap(),
        "[s]\nn = 3\nb = true\n"
    );
}

#[test]
fn refusals() {
    let corrupt = |text: &str| matches!(decode(text.as_bytes()), Err(Error::Corrupt(_)));
    assert!(corrupt("[open\nk = v\n"));
    assert!(corrupt("[s] trailing\n"));
    assert!(corrupt("  indented first\n"));
    assert!(corrupt("[s]\nk = 1\nk = 2\n"));
    assert!(corrupt("= no key\n"));
    let lose = |value: Value<'static>| matches!(encode(value), Err(Error::WouldLoseData(_)));
    assert!(lose(s("not a map")));
    assert!(lose(map(vec![("s", map(vec![("deep", map(vec![]))]))])));
    assert!(lose(map(vec![("list", Value::Array(vec![]))])));
    assert!(lose(map(vec![("a=b", s("x"))])));
    assert!(lose(map(vec![("k", s(" padded"))])));
    assert!(lose(map(vec![("k", s("a\n\nb"))])));
    assert!(lose(map(vec![("bad]", map(vec![]))])));
}

#[test]
fn probe() {
    assert_eq!(IniProbe.probe(SAMPLE), Confidence::Weak);
    assert_eq!(IniProbe.probe(b"[section]\n"), Confidence::Weak);
    assert_eq!(IniProbe.probe(b"key=value\n"), Confidence::Weak);
    assert_eq!(IniProbe.probe(b"{\"json\": 1}"), Confidence::No);
    assert_eq!(IniProbe.probe(b"- yaml\n"), Confidence::No);
    assert_eq!(IniProbe.probe(b"\x89PNG"), Confidence::No);
}
