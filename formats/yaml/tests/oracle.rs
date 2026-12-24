//! Tests against handwritten pairs: each `yaml-<name>.yaml` is a YAML 1.2.2
//! spec example the subset reads (or a realistic file) and
//! `yaml-<name>.yaml.json` its expected value, written by hand and checked
//! with Python's `json` (see `fixtures.sh`). No YAML library is the oracle.

mod support;

use primateria_core::{
    DecodeContext, Decoder, EncodeOptions, Encoder, Error, Image, ImageBuffer, Limits, Object,
    Probe, Result,
};

/// Test values own their strings.
type Value = primateria_core::Value<'static>;
use primateria_format_yaml::{YamlDecoder, YamlEncoder, YamlProbe};
use support::parse_json;

fn fixtures() -> Vec<(String, Vec<u8>, String)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures");
    let mut pairs: Vec<_> = std::fs::read_dir(dir)
        .expect("fixture dir")
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_str().unwrap();
            name.starts_with("yaml-") && name.ends_with(".yaml")
        })
        .map(|path| {
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            let yaml = std::fs::read(&path).unwrap();
            let json = std::fs::read_to_string(format!("{}.json", path.display())).unwrap();
            (name, yaml, json)
        })
        .collect();
    pairs.sort();
    assert!(pairs.len() >= 39, "found {} fixture pairs", pairs.len());
    pairs
}

fn decode_with(bytes: &[u8], limits: &Limits) -> Result<Value> {
    let object = YamlDecoder.decode(bytes, &DecodeContext::new(limits))?;
    Ok(object.as_data().expect("data object").clone().into_owned())
}

fn decode(bytes: &[u8]) -> Result<Value> {
    decode_with(bytes, &Limits::default())
}

fn encode(value: &Value) -> Vec<u8> {
    YamlEncoder
        .encode(&Object::Data(value.clone()), &EncodeOptions::default())
        .unwrap()
}

/// Exact equality: NaN equals NaN and -0.0 differs from 0.0.
fn assert_same(got: &Value, expected: &Value, what: &str) {
    assert_eq!(format!("{got:#?}"), format!("{expected:#?}"), "{what}");
}

fn s(text: &str) -> Value {
    Value::String(text.to_owned().into())
}

fn map(entries: &[(&str, Value)]) -> Value {
    Value::Map(
        entries
            .iter()
            .map(|(key, value)| (key.to_string().into(), value.clone()))
            .collect(),
    )
}

#[test]
fn decodes_every_fixture_to_its_expected_json() {
    for (name, yaml, json) in fixtures() {
        let got = decode(&yaml).unwrap_or_else(|err| panic!("{name}: {err}"));
        assert_same(&got, &parse_json(&json), &name);
    }
}

#[test]
fn expected_json_reads_the_same_as_yaml() {
    // JSON is YAML 1.2; Python's NaN and Infinity are not JSON, so not YAML.
    for (name, _, json) in fixtures() {
        if json.contains("NaN") || json.contains("Infinity") {
            continue;
        }
        let got = decode(json.as_bytes()).unwrap_or_else(|err| panic!("{name}.json: {err}"));
        assert_same(&got, &parse_json(&json), &name);
    }
}

#[test]
fn every_fixture_round_trips() {
    for (name, yaml, _) in fixtures() {
        let value = decode(&yaml).unwrap();
        let text = encode(&value);
        assert!(text.ends_with(b"\n"), "{name}");
        let again = decode(&text)
            .unwrap_or_else(|err| panic!("{name}: {err}\n{}", String::from_utf8_lossy(&text)));
        assert_same(&again, &value, &name);
        assert_eq!(encode(&again), text, "{name}: deterministic");
    }
}

#[test]
fn crlf_and_a_bom_decode_the_same() {
    for (name, yaml, _) in fixtures() {
        let text = String::from_utf8(yaml.clone()).unwrap();
        let crlf = format!("\u{FEFF}{}", text.replace('\n', "\r\n"));
        assert_same(
            &decode(crlf.as_bytes()).unwrap(),
            &decode(&yaml).unwrap(),
            &name,
        );
    }
}

#[test]
fn tricky_strings_stay_strings() {
    let tricky = [
        "yes",
        "no",
        "on",
        "off",
        "y",
        "1.0",
        "1",
        "-1",
        "0x1F",
        "0o7",
        "1e3",
        ".inf",
        ".nan",
        "null",
        "Null",
        "~",
        "true",
        "False",
        "",
        " ",
        "a: b",
        "a:",
        "#x",
        "a #b",
        "- x",
        "-",
        "? x",
        ":x",
        "[a]",
        "{a: 1}",
        "*a",
        "&a",
        "!tag",
        "|",
        ">",
        "'q'",
        "\"q\"",
        "%x",
        "@x",
        "`x",
        " leading",
        "trailing ",
        "multi\nline\ntext\n",
        "\n",
        "tab\there",
        "\r\n",
        "...",
        "---",
        "--- x",
        "\u{85}",
        "\u{2028}",
        "\u{FEFF}x",
        "\0",
        "\x7F",
        "é ü 日本",
        "<<",
        "back\\slash",
        "a\"b'c",
    ];
    for text in tricky {
        let value = Value::String(text.to_owned().into());
        let yaml = encode(&value);
        assert_same(
            &decode(&yaml).unwrap(),
            &value,
            &format!("{text:?} as {yaml:?}"),
        );
        // As a key, as a value in a map, in a sequence.
        let nested = map(&[(
            text,
            Value::Array(vec![value.clone(), map(&[(text, value)])]),
        )]);
        let yaml = encode(&nested);
        assert_same(
            &decode(&yaml).unwrap(),
            &nested,
            &format!("{text:?} nested"),
        );
    }
}

#[test]
fn encoder_writes_block_style() {
    let value = map(&[
        ("name", s("primateria")),
        (
            "list",
            Value::Array(vec![Value::Int(1), s("two"), Value::Null]),
        ),
        (
            "maps",
            Value::Array(vec![
                map(&[("a", Value::Int(1)), ("b", Value::Bool(true))]),
                map(&[("c", Value::Array(vec![Value::Float(0.5)]))]),
            ]),
        ),
        (
            "nested",
            Value::Array(vec![
                Value::Array(vec![s("x"), s("z")]),
                Value::Array(vec![]),
            ]),
        ),
        ("empty", map(&[])),
        (
            "floats",
            Value::Array(vec![
                Value::Float(1.0),
                Value::Float(1e16),
                Value::Float(f64::NEG_INFINITY),
            ]),
        ),
        (
            "when",
            Value::DateTime("1979-05-27T07:32:00Z".to_owned().into()),
        ),
        ("quoted", s("1.0")),
        ("text", s("two\nlines")),
    ]);
    let expected = "\
name: primateria
list:
  - 1
  - two
  - null
maps:
  - a: 1
    b: true
  - c:
      - 0.5
nested:
  - - x
    - z
  - []
empty: {}
floats:
  - 1.0
  - 1e+16
  - -.inf
when: 1979-05-27T07:32:00Z
quoted: \"1.0\"
text: \"two\\nlines\"
";
    assert_eq!(String::from_utf8(encode(&value)).unwrap(), expected);
}

#[test]
fn root_scalars_are_alone_on_their_line() {
    for (value, yaml) in [
        (Value::Null, "null\n"),
        (Value::Bool(false), "false\n"),
        (Value::Int(-7), "-7\n"),
        (Value::Float(f64::NAN), ".nan\n"),
        (s("plain text"), "plain text\n"),
        (s("..."), "\"...\"\n"),
        (Value::Array(vec![]), "[]\n"),
        (map(&[]), "{}\n"),
    ] {
        assert_eq!(String::from_utf8(encode(&value)).unwrap(), yaml);
        assert_same(&decode(yaml.as_bytes()).unwrap(), &value, yaml);
    }
}

#[test]
fn plain_scalars_follow_the_core_schema_and_quoted_ones_are_strings() {
    let yaml = "\
- ~
- null
-
- TRUE
- false
- yes
- No
- on
- 0o17
- 0xff
- -12
- +.INF
- 1.5e3
- '1'
- \"true\"
- 'null'
";
    let expected = Value::Array(vec![
        Value::Null,
        Value::Null,
        Value::Null,
        Value::Bool(true),
        Value::Bool(false),
        s("yes"),
        s("No"),
        s("on"),
        Value::Int(15),
        Value::Int(255),
        Value::Int(-12),
        Value::Float(f64::INFINITY),
        Value::Float(1500.0),
        s("1"),
        s("true"),
        s("null"),
    ]);
    assert_same(&decode(yaml.as_bytes()).unwrap(), &expected, "core schema");
}

#[test]
fn keys_are_their_source_text() {
    let yaml = "1: a\nnull: b\n~: c\n0x10: d\n\"q\": e\n<<: f\ntrue: g\n";
    let expected = map(&[
        ("1", s("a")),
        ("null", s("b")),
        ("~", s("c")),
        ("0x10", s("d")),
        ("q", s("e")),
        ("<<", s("f")),
        ("true", s("g")),
    ]);
    assert_same(&decode(yaml.as_bytes()).unwrap(), &expected, "keys");
}

#[test]
fn anchors_on_keys_and_on_nodes() {
    let yaml = "&k a: 1\nb: *k\nc: &m\n  x: 1\nd: *m\ne: [&s v, *s]\n";
    let expected = map(&[
        ("a", Value::Int(1)),
        ("b", s("a")),
        ("c", map(&[("x", Value::Int(1))])),
        ("d", map(&[("x", Value::Int(1))])),
        ("e", Value::Array(vec![s("v"), s("v")])),
    ]);
    assert_same(&decode(yaml.as_bytes()).unwrap(), &expected, "anchors");
}

#[test]
fn unsupported_features_have_their_messages() {
    for (yaml, message) in [
        ("a: !!str 1\n", "yaml: tags"),
        ("!local {a: 1}\n", "yaml: tags"),
        ("- !x 1\n", "yaml: tags"),
        ("[!x a]\n", "yaml: tags"),
        ("--- !<tag:clarkevans.com,2002:invoice>\na: 1\n", "yaml: tags"),
        ("? a\n: b\n", "yaml: complex keys"),
        ("- ? a\n", "yaml: complex keys"),
        ("[a, b]: c\n", "yaml: complex keys"),
        ("{a: 1}: c\n", "yaml: complex keys"),
        ("x: 1\n[a]: c\n", "yaml: complex keys"),
        ("{[a]: b}\n", "yaml: complex keys"),
        ("[[a]: b]\n", "yaml: complex keys"),
        ("[? a : b]\n", "yaml: complex keys"),
        ("a: &x 1\n*x : 2\n", "yaml: complex keys"),
        ("a\n---\nb\n", "yaml: multiple documents"),
        ("---\na\n...\n---\nb\n", "yaml: multiple documents"),
        ("a: 1\n...\nb: 2\n", "yaml: multiple documents"),
        ("# Ranking of 1998 home runs\n---\n- Mark McGwire\n\n# Team ranking\n---\n- Chicago Cubs\n", "yaml: multiple documents"),
        ("%YAML 1.2\n---\na\n", "yaml: directives"),
        ("%TAG ! tag:example.com,2000:\n---\na\n", "yaml: directives"),
        ("\u{FEFF}%YAML 1.2\n---\n", "yaml: directives"),
    ] {
        match decode(yaml.as_bytes()) {
            Err(Error::UnsupportedFeature(got)) => assert_eq!(got, message, "{yaml:?}"),
            other => panic!("{yaml:?}: {other:?}"),
        }
    }
}

#[test]
fn malformed_input_is_corrupt() {
    for yaml in [
        "a: 1\na: 2\n",
        "{a: 1, a: 2}\n",
        "a:\n\tb: 1\n",
        "\ta: 1\n",
        "- a\n\t- b\n",
        "\"open\n",
        "'open\n",
        "[a, b\n",
        "{a: 1\n",
        "[a, b}\n",
        "a: *nope\n",
        "a: &x [*x]\n",
        "\"\\q\"\n",
        "\"\\x4\"\n",
        "\"\\ud800\"\n",
        "\"\\udc00\"\n",
        "\"\\U00110000\"\n",
        "a:\n  b: 1\n c: 2\n",
        "a: b: c\n",
        "a: - b\n",
        "- a\n  b: c\n",
        "a: 1\n  b: 2\n",
        "a: [1]x\n",
        "key: \"a\" b\n",
        "]\n",
        "a: |0\n  x\n",
        "a: |x\n",
        "a: |\n    \n  x\n",
        "a: &x &y 1\n",
        "a: &x *y\n",
        "\"a\n...\nb\"\n",
        "[a,\n---\n]\n",
        "a: \x01\n",
        "@x\n",
        "a: `b`\n",
    ] {
        match decode(yaml.as_bytes()) {
            Err(Error::Corrupt(_)) => {}
            other => panic!("{yaml:?}: {other:?}"),
        }
    }
    assert!(matches!(
        decode(b"a: \xC3\x28\n"),
        Err(Error::Corrupt("yaml: invalid UTF-8"))
    ));
}

#[test]
fn values_outside_the_ir_would_lose_data() {
    for yaml in [
        "9223372036854775808\n",
        "- -9223372036854775809\n",
        "a: 0x10000000000000000\n",
        "[0o2000000000000000000000]\n",
        "a: 1e400\n",
        "-1.8e308\n",
    ] {
        assert!(
            matches!(decode(yaml.as_bytes()), Err(Error::WouldLoseData(_))),
            "{yaml:?}"
        );
    }
    // Quoted, they are strings.
    assert_same(
        &decode(b"\"9223372036854775808\"").unwrap(),
        &s("9223372036854775808"),
        "quoted",
    );
}

#[test]
fn json_documents_read_as_json_does() {
    let json =
        "{\"a\":[1,-0.5,1E+2,true,null,\"\\u00e9\\ud83d\\ude00\\/\"],\n\t\"b\" : {}, \"c\":[]}";
    let expected = map(&[
        (
            "a",
            Value::Array(vec![
                Value::Int(1),
                Value::Float(-0.5),
                Value::Float(100.0),
                Value::Bool(true),
                Value::Null,
                s("\u{e9}\u{1F600}/"),
            ]),
        ),
        ("b", map(&[])),
        ("c", Value::Array(vec![])),
    ]);
    assert_same(&decode(json.as_bytes()).unwrap(), &expected, "json");
    assert_same(&decode(b"\"x\"").unwrap(), &s("x"), "json string");
    assert_same(&decode(b"  42  ").unwrap(), &Value::Int(42), "json number");
}

#[test]
fn empty_documents_are_null() {
    for yaml in [
        "",
        "\n",
        "# only a comment\n",
        "---\n",
        "---\n...\n",
        "...\n",
        "--- # c\n",
    ] {
        assert_same(&decode(yaml.as_bytes()).unwrap(), &Value::Null, yaml);
    }
}

/// Classic "billion laughs": nine levels of nine aliases each.
fn alias_bomb() -> String {
    let mut yaml = String::from(
        "a: &a [\"lol\",\"lol\",\"lol\",\"lol\",\"lol\",\"lol\",\"lol\",\"lol\",\"lol\"]\n",
    );
    for (prev, next) in ["a", "b", "c", "d", "e", "f", "g", "h"]
        .iter()
        .zip(["b", "c", "d", "e", "f", "g", "h", "i"])
    {
        let refs = vec![format!("*{prev}"); 9].join(",");
        yaml.push_str(&format!("{next}: &{next} [{refs}]\n"));
    }
    yaml
}

#[test]
fn an_alias_bomb_hits_the_node_limit_before_it_is_built() {
    // 9^9 strings in full; a small limit keeps the test light, and the
    // check runs before each copy, so the work stays under the limit.
    let limits = Limits {
        max_data_nodes: 100_000,
        ..Limits::default()
    };
    let start = std::time::Instant::now();
    assert!(matches!(
        decode_with(alias_bomb().as_bytes(), &limits),
        Err(Error::LimitExceeded("data nodes"))
    ));
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    // A small expansion under the limit works, and counts every copy.
    let small = "a: &a [1, 2]\nb: [*a, *a]\n";
    assert!(decode(small.as_bytes()).is_ok());
    // a: 1 map + 1 seq + 2 ints, anchor copy 3, b: 1 seq + 2 * 3 = 14 nodes.
    let tight = |nodes| Limits {
        max_data_nodes: nodes,
        ..Limits::default()
    };
    assert!(decode_with(small.as_bytes(), &tight(14)).is_ok());
    assert!(matches!(
        decode_with(small.as_bytes(), &tight(13)),
        Err(Error::LimitExceeded("data nodes"))
    ));
}

#[test]
fn the_text_that_aliases_and_anchors_copy_is_bounded() {
    let limits = Limits {
        max_input_bytes: 1 << 20,
        ..Limits::default()
    };
    let text = "v".repeat(1000);
    let value = |uses: usize| format!("- &a {text}\n{}", "- *a\n".repeat(uses));
    let key = |uses: usize| format!("- &a {{{text}: 1}}\n{}", "- *a\n".repeat(uses));
    // Each anchor keeps a copy of all that is inside it.
    let nested = |anchors: usize| {
        let open: String = (0..anchors).map(|i| format!("&a{i} [")).collect();
        format!("{open}{}{}", "v".repeat(100_000), "]".repeat(anchors))
    };
    for (few, many) in [
        (value(1000), value(1200)),
        (key(1000), key(1200)),
        (nested(10), nested(12)),
    ] {
        assert!(decode_with(few.as_bytes(), &limits).is_ok());
        assert!(matches!(
            decode_with(many.as_bytes(), &limits),
            Err(Error::LimitExceeded("yaml: repeated text"))
        ));
        assert!(decode(many.as_bytes()).is_ok());
    }
}

#[test]
fn nesting_past_the_depth_limit_is_refused() {
    let flow = |depth: usize| format!("{}{}", "[".repeat(depth), "]".repeat(depth));
    assert!(decode(flow(128).as_bytes()).is_ok());
    assert!(matches!(
        decode(flow(129).as_bytes()),
        Err(Error::LimitExceeded("data depth"))
    ));
    let block = |depth: usize| {
        (0..depth)
            .map(|level| format!("{}k:\n", "  ".repeat(level)))
            .collect::<String>()
            + &"  ".repeat(depth)
            + "v\n"
    };
    assert!(decode(block(128).as_bytes()).is_ok());
    assert!(matches!(
        decode(block(129).as_bytes()),
        Err(Error::LimitExceeded("data depth"))
    ));
    let dashes = |depth: usize| format!("{}x\n", "- ".repeat(depth));
    assert!(decode(dashes(128).as_bytes()).is_ok());
    assert!(matches!(
        decode(dashes(129).as_bytes()),
        Err(Error::LimitExceeded("data depth"))
    ));
    // An alias adds its anchor's height where it is used.
    let deep = format!("a: &d {}\nb: *d\nc: [*d]\n", flow(127));
    assert!(matches!(
        decode(deep.as_bytes()),
        Err(Error::LimitExceeded("data depth"))
    ));
    assert!(decode(format!("a: &d {}\nb: *d\n", flow(127)).as_bytes()).is_ok());
}

#[test]
fn probe_is_weak_on_text_and_no_otherwise() {
    for (_, yaml, json) in fixtures() {
        assert_eq!(YamlProbe.probe(&yaml), primateria_core::Confidence::Weak);
        assert_eq!(
            YamlProbe.probe(json.as_bytes()),
            primateria_core::Confidence::Weak
        );
    }
    assert_eq!(YamlProbe.probe(b"a: 1\0"), primateria_core::Confidence::No);
    assert_eq!(
        YamlProbe.probe(b"a: \xFF\n"),
        primateria_core::Confidence::No
    );
}

#[test]
fn every_prefix_and_byte_flips_never_panic_or_hang() {
    for (name, yaml, _) in fixtures() {
        for len in 0..yaml.len() {
            let _ = decode(&yaml[..len]);
        }
        let mut flipped = yaml.clone();
        for i in 0..256 {
            let at = i * yaml.len() / 256;
            let mask = [0x01, 0x20, 0x40, 0x80, 0xFF][i % 5];
            flipped[at] = yaml[at] ^ mask;
            if let Ok(value) = decode(&flipped) {
                assert!(decode(&encode(&value)).is_ok(), "{name}: flip {at}");
            }
            flipped[at] = yaml[at];
        }
    }
}

#[test]
fn non_data_objects_are_a_class_mismatch() {
    let image = Object::Image(Image::new(ImageBuffer::rgba8(1, 1, vec![0; 4]).unwrap()));
    assert!(matches!(
        YamlEncoder.encode(&image, &EncodeOptions::default()),
        Err(Error::ClassMismatch { .. })
    ));
}

#[test]
fn utf16_with_a_bom_reads_like_utf8() {
    let yaml = "nome: João\nitens:\n  - 😀\n";
    let utf8 = decode(yaml.as_bytes()).unwrap();
    for (bom, unit) in [
        ([0xFF, 0xFE], u16::to_le_bytes as fn(u16) -> [u8; 2]),
        ([0xFE, 0xFF], u16::to_be_bytes),
    ] {
        let input: Vec<u8> = bom
            .into_iter()
            .chain(yaml.encode_utf16().flat_map(unit))
            .collect();
        assert_eq!(decode(&input).unwrap(), utf8);
    }
    assert!(matches!(
        decode(b"\xFF\xFEa\0:"),
        Err(Error::Corrupt("yaml: invalid UTF-16"))
    ));
}
