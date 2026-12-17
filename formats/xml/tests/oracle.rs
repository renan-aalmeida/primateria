//! Tests against Python 3.13's expat and ElementTree as the oracle, through
//! committed files: each `xml-<name>.xml.json` is `formats/xml/fixtures.py`'s
//! mapping of `xml-<name>.xml` by the Primateria XML convention. The script also
//! wrote `xml-newlines.xml` and `xml-catalog.xml`, and its docstring lists
//! where Python is not an independent check.
//!
//! Python's `xml.etree.ElementTree.fromstring` also parsed, without error,
//! `encode(decode(fixture))` for every fixture and the output of
//! `edges::encodes_the_convention_exactly` (whose undeclared `p:` prefix
//! needed an `xmlns:p` for ElementTree's namespace check; plain expat took it
//! as is). Checked once during development, on 2026-12-15, Python 3.13.9.

mod support;

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Limits, Object, Probe,
    Result,
};

/// Test values own their strings.
type Value = primateria_core::Value<'static>;
use primateria_format_xml::{XmlDecoder, XmlEncoder, XmlProbe};

const FIXTURES: [&str; 10] = [
    "xml-rss.xml",
    "xml-pom.xml",
    "xml-svg.xml",
    "xml-markup.xml",
    "xml-entities.xml",
    "xml-newlines.xml",
    "xml-repeated.xml",
    "xml-mixed.xml",
    "xml-unicode.xml",
    "xml-catalog.xml",
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn decode(bytes: &[u8]) -> Result<Value> {
    let object = XmlDecoder.decode(bytes, &DecodeContext::new(&Limits::default()))?;
    Ok(object.as_data().expect("data object").clone().into_owned())
}

fn encode(value: &Value) -> Result<Vec<u8>> {
    XmlEncoder.encode(&Object::Data(value.clone()), &EncodeOptions::default())
}

#[test]
fn decodes_every_fixture_like_python() {
    for name in FIXTURES {
        let ours = decode(&fixture(name)).unwrap_or_else(|err| panic!("{name}: {err}"));
        let json = String::from_utf8(fixture(&format!("{name}.json"))).expect("UTF-8 JSON");
        assert_eq!(ours, support::parse(&json), "{name}");
    }
}

#[test]
fn every_fixture_probes_certain() {
    for name in FIXTURES {
        assert_eq!(
            XmlProbe.probe(&fixture(name)),
            Confidence::Certain,
            "{name}"
        );
    }
}

#[test]
fn every_fixture_round_trips() {
    // Mixed content round-trips too: the decode already dropped where its
    // text sat, and the encoder writes `#text` on its own line, which the
    // next decode trims back.
    for name in FIXTURES {
        let value = decode(&fixture(name)).unwrap();
        let encoded = encode(&value).unwrap_or_else(|err| panic!("{name}: {err}"));
        assert_eq!(encode(&value).unwrap(), encoded, "{name}: deterministic");
        assert!(encoded.starts_with(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
        assert!(encoded.ends_with(b">\n"), "{name}");
        assert_eq!(decode(&encoded).unwrap(), value, "{name}");
    }
}

#[test]
fn every_prefix_errors_until_the_root_closes_and_never_panics() {
    for name in FIXTURES {
        let file = fixture(name);
        let full = decode(&file).unwrap();
        // The catalog repeats one product shape and takes ~30 ms a decode in
        // debug builds: every prefix near its ends, a stride between.
        let step = if file.len() > 8192 { 251 } else { 1 };
        let lens =
            (0..file.len()).filter(|&len| len < 512 || len + 128 > file.len() || len % step == 0);
        for len in lens {
            match decode(&file[..len]) {
                Ok(value) => assert_eq!(value, full, "{name}: prefix {len}"),
                Err(err) => assert!(
                    matches!(err, Error::Corrupt(_)),
                    "{name}: prefix {len}: {err}"
                ),
            }
        }
    }
}

#[test]
fn single_byte_flips_never_panic() {
    for name in FIXTURES {
        let file = fixture(name);
        let mut flipped = file.clone();
        for k in 0..256 {
            let at = k * file.len() / 256;
            flipped[at] = file[at] ^ [0x01, 0x20, 0x80, 0xFF][k % 4];
            // Whatever decodes must encode and decode back to itself.
            if let Ok(value) = decode(&flipped) {
                let encoded =
                    encode(&value).unwrap_or_else(|err| panic!("{name}: flip {at}: {err}"));
                assert_eq!(decode(&encoded).unwrap(), value, "{name}: flip {at}");
            }
            flipped[at] = file[at];
        }
    }
}
