//! Tests against Python 3.13's `tomllib` as the oracle, through committed
//! files: each `toml-<name>.toml` has a `toml-<name>.toml.json` that
//! `formats/toml/fixtures.py` wrote from `tomllib`'s result. JSON has no
//! datetimes and no inf/nan, so the script writes datetimes as the text we
//! keep, and `{"$float": "inf"}`-style tags for the special floats;
//! `support::same_value` treats our `DateTime(s)` as equal to its `String(s)`.

mod support;

use primateria_core::{
    Class, Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Image, ImageBuffer,
    Limits, Object, Probe, Result,
};
use primateria_format_toml::{TomlDecoder, TomlEncoder, TomlProbe};
use support::{parse_json, same_value};

/// Test values own their strings.
type Value = primateria_core::Value<'static>;

const FIXTURES: [&str; 10] = [
    "toml-spec-example.toml",
    "toml-cargo.toml",
    "toml-pyproject.toml",
    "toml-strings.toml",
    "toml-numbers.toml",
    "toml-datetimes.toml",
    "toml-array-tables.toml",
    "toml-dotted.toml",
    "toml-inline.toml",
    "toml-unicode.toml",
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn decode_with(bytes: &[u8], limits: &Limits) -> Result<Value> {
    let object = TomlDecoder.decode(bytes, &DecodeContext::new(limits))?;
    Ok(object.as_data().expect("data object").clone().into_owned())
}

fn decode(bytes: &[u8]) -> Result<Value> {
    decode_with(bytes, &Limits::default())
}

fn encode(value: &Value) -> Result<Vec<u8>> {
    TomlEncoder.encode(&Object::Data(value.clone()), &EncodeOptions::default())
}

fn map(entries: Vec<(&str, Value)>) -> Value {
    Value::Map(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_owned().into(), v))
            .collect(),
    )
}

/// decode(encode(value)) is value, and encoding is deterministic.
fn assert_round_trip(value: &Value, what: &str) -> String {
    let text = encode(value).unwrap_or_else(|err| panic!("{what}: encode: {err}"));
    assert_eq!(encode(value).unwrap(), text, "{what}: deterministic");
    let again = decode(&text).unwrap_or_else(|err| {
        panic!(
            "{what}: decode of our output: {err}\n{}",
            String::from_utf8_lossy(&text)
        )
    });
    assert!(
        same_value(&again, value),
        "{what}: round trip differs\n{}",
        String::from_utf8_lossy(&text)
    );
    String::from_utf8(text).expect("UTF-8 output")
}

#[test]
fn decodes_every_fixture_like_tomllib() {
    for name in FIXTURES {
        let ours = decode(&fixture(name)).unwrap_or_else(|err| panic!("{name}: {err}"));
        let json = String::from_utf8(fixture(&format!("{name}.json"))).expect("UTF-8 JSON");
        let expected = parse_json(&json);
        assert!(
            same_value(&ours, &expected),
            "{name}: differs from tomllib\nours: {ours:?}\ntomllib: {expected:?}"
        );
    }
}

#[test]
fn every_fixture_round_trips() {
    for name in FIXTURES {
        let value = decode(&fixture(name)).unwrap();
        let text = assert_round_trip(&value, name);
        assert!(text.ends_with('\n'), "{name}: final newline");
    }
}

#[test]
fn a_map_before_a_scalar_is_written_inline() {
    let value = map(vec![
        ("server", map(vec![("host", Value::String("h".into()))])),
        ("port", Value::Int(80)),
        ("tail", map(vec![("x", Value::Int(1))])),
    ]);
    let text = assert_round_trip(&value, "inline rule");
    assert_eq!(
        text,
        "server = { host = \"h\" }\nport = 80\n\n[tail]\nx = 1\n"
    );
}

#[test]
fn arrays_of_maps_are_sections_only_when_trailing() {
    let point = |x| map(vec![("x", Value::Int(x))]);
    let value = map(vec![
        ("early", Value::Array(vec![point(1), point(2)])),
        ("mixed", Value::Array(vec![point(3), Value::Int(4)])),
        ("empty", Value::Array(vec![])),
        ("name", Value::String("n".into())),
        (
            "groups",
            Value::Array(vec![
                map(vec![
                    ("id", Value::Int(1)),
                    ("members", Value::Array(vec![point(5), point(6)])),
                ]),
                map(vec![
                    ("sub", map(vec![("deep", Value::Bool(true))])),
                    ("after", Value::Int(2)),
                ]),
                map(vec![]),
            ]),
        ),
    ]);
    let text = assert_round_trip(&value, "arrays of maps");
    assert_eq!(
        text,
        "\
early = [{ x = 1 }, { x = 2 }]
mixed = [{ x = 3 }, 4]
empty = []
name = \"n\"

[[groups]]
id = 1

[[groups.members]]
x = 5

[[groups.members]]
x = 6

[[groups]]
sub = { deep = true }
after = 2

[[groups]]
"
    );
}

#[test]
fn values_toml_cannot_hold_would_lose_data() {
    assert!(matches!(
        encode(&Value::Array(vec![])),
        Err(Error::WouldLoseData("toml: the top level must be a table"))
    ));
    assert!(matches!(
        encode(&map(vec![("a", map(vec![("b", Value::Null)]))])),
        Err(Error::WouldLoseData("toml: null"))
    ));
}

#[test]
fn non_data_objects_are_a_class_mismatch() {
    let image = Image::new(ImageBuffer::rgba8(1, 1, vec![0; 4]).unwrap());
    assert!(matches!(
        TomlEncoder.encode(&Object::Image(image), &EncodeOptions::default()),
        Err(Error::ClassMismatch {
            from: Class::Image,
            to: Class::Data
        })
    ));
}

#[test]
fn every_prefix_and_bit_flip_never_panics() {
    for name in FIXTURES {
        let file = fixture(name);
        for len in 0..=file.len() {
            let _ = decode(&file[..len]);
        }
        let mut flipped = file.clone();
        for i in 0..256 {
            // Spread over the file; the masks hit ASCII, UTF-8 lead and quote bits.
            let at = (i * 7919) % file.len();
            let mask = [0x01, 0x02, 0x20, 0x40, 0x80, 0xFF][i % 6];
            flipped[at] = file[at] ^ mask;
            if let Ok(value) = decode(&flipped) {
                // Whatever decodes also encodes or refuses cleanly.
                let _ = encode(&value);
            }
            flipped[at] = file[at];
        }
    }
}

#[test]
fn depth_and_node_limits_apply() {
    let deep_array = format!("a = {}1{}", "[".repeat(200), "]".repeat(200));
    let deep_inline = format!("a = {}{}", "{b = ".repeat(200), "}".repeat(200));
    let deep_header = format!("[{}]", vec!["t"; 200].join("."));
    let deep_dotted = format!("{} = 1", vec!["k"; 200].join("."));
    for text in [&deep_array, &deep_inline, &deep_header, &deep_dotted] {
        assert!(
            matches!(
                decode(text.as_bytes()),
                Err(Error::LimitExceeded("data depth"))
            ),
            "{}",
            &text[..20]
        );
    }
    // 127 arrays under the root are 128 deep: exactly the default limit.
    let at_limit = format!("a = {}1{}", "[".repeat(127), "]".repeat(127));
    assert!(decode(at_limit.as_bytes()).is_ok());

    let many = format!("a = [{}]", vec!["1"; 1000].join(","));
    let limits = Limits {
        max_data_nodes: 1000,
        ..Limits::default()
    };
    assert!(matches!(
        decode_with(many.as_bytes(), &limits),
        Err(Error::LimitExceeded("data nodes"))
    ));
    let limits = Limits {
        max_data_nodes: 1002,
        ..Limits::default()
    };
    assert!(decode_with(many.as_bytes(), &limits).is_ok());
}

#[test]
fn probe_is_weak_on_toml_and_no_on_json_yaml_and_others() {
    for name in FIXTURES {
        assert_eq!(TomlProbe.probe(&fixture(name)), Confidence::Weak, "{name}");
        // tomllib's JSON is not TOML.
        assert_eq!(
            TomlProbe.probe(&fixture(&format!("{name}.json"))),
            Confidence::No,
            "{name}.json"
        );
    }
    for text in [
        "[1, 2]\n",
        "[\n  \"a\"\n]\n",
        "{\"a\": 1}\n",
        "name: primateria\nlist:\n  - a\n",
        "- a\n- b\n",
        "%YAML 1.2\n---\na: 1\n",
    ] {
        assert_eq!(TomlProbe.probe(text.as_bytes()), Confidence::No, "{text:?}");
    }
    assert_eq!(TomlProbe.probe(&fixture("qoi-rgb.qoi")), Confidence::No);
}
