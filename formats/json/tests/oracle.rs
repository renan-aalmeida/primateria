//! Tests against Python 3.13's `json` module as the oracle, through committed
//! files: each `json-<name>.json` is a source and `json-<name>.json.expected`
//! is what Python writes for it,
//!
//! ```text
//! json.dumps(json.load(f), indent=2, ensure_ascii=False) + "\n"
//! ```
//!
//! `formats/json/fixtures.py` writes both. The tests never run Python.

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Limits, Object, Probe,
    Result,
};

/// Test values own their strings.
type Value = primateria_core::Value<'static>;
use primateria_format_json::{JsonDecoder, JsonEncoder, JsonProbe};

const FIXTURES: [&str; 7] = [
    "json-nested.json",
    "json-unicode.json",
    "json-surrogates.json",
    "json-numbers.json",
    "json-empty.json",
    "json-deep.json",
    "json-api.json",
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).expect("read fixture")
}

fn expected(name: &str) -> Vec<u8> {
    fixture(&format!("{name}.expected"))
}

fn decode_with(bytes: &[u8], limits: &Limits) -> Result<Value> {
    match JsonDecoder.decode(bytes, &DecodeContext::new(limits))? {
        Object::Data(value) => Ok(value.into_owned()),
        other => panic!("not a data object: {other:?}"),
    }
}

fn decode(bytes: &[u8]) -> Result<Value> {
    decode_with(bytes, &Limits::default())
}

fn encode(value: Value) -> Result<Vec<u8>> {
    JsonEncoder.encode(&Object::Data(value), &EncodeOptions::default())
}

fn depth(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(depth).max().unwrap_or(0),
        Value::Map(entries) => 1 + entries.iter().map(|(_, v)| depth(v)).max().unwrap_or(0),
        _ => 0,
    }
}

#[test]
fn encodes_every_fixture_byte_for_byte_like_python() {
    for name in FIXTURES {
        let value = decode(&fixture(name)).unwrap_or_else(|err| panic!("{name}: {err}"));
        let ours = encode(value).unwrap_or_else(|err| panic!("{name}: {err}"));
        let python = expected(name);
        let ours_lines = String::from_utf8(ours).expect("UTF-8 output");
        let python_lines = String::from_utf8(python).expect("UTF-8 oracle");
        for (line, (a, b)) in ours_lines.lines().zip(python_lines.lines()).enumerate() {
            assert_eq!(a, b, "{name}: line {}", line + 1);
        }
        assert!(ours_lines == python_lines, "{name}: length differs");
    }
}

#[test]
fn python_output_decodes_to_the_same_value() {
    for name in FIXTURES {
        assert_eq!(
            decode(&expected(name)).unwrap(),
            decode(&fixture(name)).unwrap(),
            "{name}"
        );
    }
}

#[test]
fn fixtures_have_their_expected_shapes() {
    assert_eq!(depth(&decode(&fixture("json-deep.json")).unwrap()), 100);
    let api = fixture("json-api.json");
    assert!((45_000..55_000).contains(&api.len()), "{}", api.len());
    let Value::Map(numbers) = decode(&fixture("json-numbers.json")).unwrap() else {
        panic!("numbers is a map");
    };
    let Value::Array(ints) = &numbers[0].1 else {
        panic!("ints is an array");
    };
    assert!(ints.contains(&Value::Int(i64::MAX)) && ints.contains(&Value::Int(i64::MIN)));
}

#[test]
fn deep_fixture_meets_the_depth_limit() {
    let file = fixture("json-deep.json");
    let limits = |max_data_depth| Limits {
        max_data_depth,
        ..Limits::default()
    };
    assert!(decode_with(&file, &limits(100)).is_ok());
    assert!(matches!(
        decode_with(&file, &limits(99)),
        Err(Error::LimitExceeded("data depth"))
    ));
}

#[test]
fn every_prefix_is_corrupt_until_the_value_ends() {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    for name in FIXTURES {
        let file = fixture(name);
        let full = decode(&file).unwrap();
        // Every fixture ends in whitespace after its top-level value.
        let value_end = file.trim_ascii_end().len();
        // A debug build takes about 4 ms per decode of the 50 KB fixture, so
        // all its prefixes would take minutes: there it tries every 11th one
        // and the last 64. `cargo test --release` tries them all.
        let step = if cfg!(debug_assertions) && file.len() > 20_000 {
            11
        } else {
            1
        };
        let total = file.len();
        let lens = move |len: &usize| len % step == 0 || len + 64 >= total;
        std::thread::scope(|scope| {
            for first in 0..threads {
                let (file, full) = (&file, &full);
                scope.spawn(move || {
                    for len in (first..file.len()).step_by(threads).filter(lens) {
                        match decode(&file[..len]) {
                            Ok(value) => {
                                assert!(len >= value_end, "{name}: prefix {len} decoded");
                                assert_eq!(&value, full, "{name}: prefix {len}");
                            }
                            Err(err) => {
                                assert!(len < value_end, "{name}: prefix {len}: {err}");
                                assert!(
                                    matches!(err, Error::Corrupt(_)),
                                    "{name}: prefix {len}: {err}"
                                );
                            }
                        }
                    }
                });
            }
        });
    }
}

#[test]
fn single_byte_flips_never_panic() {
    // xorshift64: positions and masks spread over each file, the same every run.
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for name in FIXTURES {
        let file = fixture(name);
        let mut flipped = file.clone();
        for _ in 0..256 {
            let at = (next() % file.len() as u64) as usize;
            let mask = (next() % 255 + 1) as u8;
            flipped[at] = file[at] ^ mask;
            if let Ok(value) = decode(&flipped) {
                let _ = encode(value);
            }
            flipped[at] = file[at];
        }
    }
}

#[test]
fn probe_is_weak_for_every_fixture_and_no_for_other_formats() {
    for name in FIXTURES {
        assert_eq!(JsonProbe.probe(&fixture(name)), Confidence::Weak, "{name}");
        assert_eq!(JsonProbe.probe(&expected(name)), Confidence::Weak, "{name}");
    }
    for other in ["bmp-rgb24.bmp", "png-rgba8.png", "qoi-rgb.qoi"] {
        assert_eq!(JsonProbe.probe(&fixture(other)), Confidence::No, "{other}");
    }
}
