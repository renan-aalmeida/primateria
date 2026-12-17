//! Tests against Python 3.13's `csv` module as the oracle, through committed
//! files written by `formats/csv/fixtures.py`:
//!
//! - `csv-<name>.csv`: the source;
//! - `csv-<name>.csv.json`: `csv.DictReader`'s rows, with the delimiter our
//!   detection picks;
//! - `csv-<name>.csv.out`: `csv.writer`'s output for those rows with
//!   `lineterminator='\r\n'` and `QUOTE_MINIMAL`, the bytes we must write.
//!
//! The reverse check, Python's `csv.reader` reading our output back, is
//! `write_encoded_fixtures` below plus `python formats/csv/fixtures.py check`.

mod support;

use primateria_core::{
    Class, Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Image, ImageBuffer,
    Limits, Object, Probe, Result,
};

/// Test values own their strings.
type Value = primateria_core::Value<'static>;
use primateria_format_csv::{CsvDecoder, CsvEncoder, CsvProbe};

const FIXTURES: [&str; 9] = [
    "simple",
    "quoted",
    "semicolon",
    "tab",
    "crlf",
    "bom",
    "unicode",
    "empty-fields",
    "export",
];

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/{}"),
        name
    );
    std::fs::read(&path).unwrap_or_else(|err| panic!("{path}: {err}"))
}

fn source(name: &str) -> Vec<u8> {
    fixture(&format!("csv-{name}.csv"))
}

fn python_rows(name: &str) -> Value {
    let json = fixture(&format!("csv-{name}.csv.json"));
    support::parse_json(std::str::from_utf8(&json).unwrap())
}

fn decode_with(bytes: &[u8], limits: &Limits) -> Result<Value> {
    let object = CsvDecoder.decode(bytes, &DecodeContext::new(limits))?;
    Ok(object.as_data().expect("data object").clone().into_owned())
}

fn decode(bytes: impl AsRef<[u8]>) -> Result<Value> {
    decode_with(bytes.as_ref(), &Limits::default())
}

fn encode(value: &Value) -> Result<Vec<u8>> {
    CsvEncoder.encode(&Object::Data(value.clone()), &EncodeOptions::default())
}

fn string(text: &str) -> Value {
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

/// Rows of string values under `keys`.
fn table(keys: &[&str], rows: &[&[&str]]) -> Value {
    Value::Array(
        rows.iter()
            .map(|row| {
                let entries: Vec<_> = keys
                    .iter()
                    .zip(*row)
                    .map(|(k, v)| (*k, string(v)))
                    .collect();
                map(&entries)
            })
            .collect(),
    )
}

fn rows(value: &Value) -> &[Value] {
    match value {
        Value::Array(rows) => rows,
        other => panic!("not an array: {other:?}"),
    }
}

fn assert_round_trips(value: &Value, what: &str) {
    let bytes = encode(value).unwrap_or_else(|err| panic!("{what}: encode: {err}"));
    let back = decode(&bytes).unwrap_or_else(|err| panic!("{what}: re-decode: {err}"));
    assert!(back == *value, "{what}: round trip changed the rows");
}

#[test]
fn decodes_every_fixture_like_python_dictreader() {
    for name in FIXTURES {
        let ours = decode(source(name)).unwrap_or_else(|err| panic!("{name}: {err}"));
        assert!(ours == python_rows(name), "{name}: rows differ from Python");
        assert!(!rows(&ours).is_empty(), "{name}: no rows");
    }
}

#[test]
fn the_export_fixture_is_a_realistic_size() {
    let file = source("export");
    assert!((40_000..60_000).contains(&file.len()), "{}", file.len());
    assert_eq!(rows(&decode(&file).unwrap()).len(), 430);
}

#[test]
fn encodes_like_python_csv_writer() {
    for name in FIXTURES {
        if name == "empty-fields" {
            continue; // see empty_fields_differ_from_python_only_by_whitespace_quoting
        }
        let ours = encode(&python_rows(name)).unwrap();
        let python = fixture(&format!("csv-{name}.csv.out"));
        assert!(
            ours == python,
            "{name}: ours {:?}\npython {:?}",
            String::from_utf8_lossy(&ours),
            String::from_utf8_lossy(&python)
        );
    }
}

#[test]
fn empty_fields_differ_from_python_only_by_whitespace_quoting() {
    // Python's csv.writer gives `... , y ,z \r\n` for the fifth line: it
    // quotes no field for leading or trailing whitespace. We do, on purpose.
    let ours = encode(&python_rows("empty-fields")).unwrap();
    let expected = b"a,b,c\r\n1,,3\r\n,,\r\n,x,\r\n\" \",\" y \",\"z \"\r\nlast,,\r\n";
    assert_eq!(
        String::from_utf8_lossy(&ours),
        String::from_utf8_lossy(expected)
    );
}

#[test]
fn every_fixture_round_trips() {
    for name in FIXTURES {
        assert_round_trips(&decode(source(name)).unwrap(), name);
    }
}

#[test]
fn probe_is_weak_on_every_fixture_and_no_on_other_formats() {
    for name in FIXTURES {
        assert_eq!(CsvProbe.probe(&source(name)), Confidence::Weak, "{name}");
        let json = fixture(&format!("csv-{name}.csv.json"));
        assert_eq!(CsvProbe.probe(&json), Confidence::No, "{name}.json");
    }
    for name in [
        "photo-like.png",
        "gray.jpg",
        "bmp-rgb24.bmp",
        "gif87a-static.gif",
        "lossless.webp",
        "ico-multi.ico",
    ] {
        assert_eq!(CsvProbe.probe(&fixture(name)), Confidence::No, "{name}");
    }
}

#[test]
fn delimiter_detection_through_the_decoder() {
    // `;` wins over the decimal commas of the data rows.
    assert_eq!(
        decode("nome;valor\nJoão;1,50\n").unwrap(),
        table(&["nome", "valor"], &[&["João", "1,50"]])
    );
    // A tie goes to `,`.
    assert_eq!(
        decode("a,b;c\n1,2;3\n").unwrap(),
        table(&["a", "b;c"], &[&["1", "2;3"]])
    );
    // Quoted delimiters do not count.
    assert_eq!(
        decode("\"a;b;c\",d\n1,2\n").unwrap(),
        table(&["a;b;c", "d"], &[&["1", "2"]])
    );
    assert_eq!(
        decode("a\tb\n1,5\t2;5\n").unwrap(),
        table(&["a", "b"], &[&["1,5", "2;5"]])
    );
    // No delimiter in the header: one column.
    assert_eq!(
        decode("name\nAnn;Bob\n\"x,y\"\n").unwrap(),
        table(&["name"], &[&["Ann;Bob"], &["x,y"]])
    );
}

#[test]
fn decoder_edges() {
    let empty = Value::Array(Vec::new());
    for input in ["", "\u{feff}", "\n\r\n\r", "a,b", "a,b\r\n", "a,b\n\n\n"] {
        assert_eq!(decode(input).unwrap(), empty, "{input:?}");
    }
    let ab = table(&["a", "b"], &[&["1", "2"], &["3", "4"]]);
    for input in [
        "a,b\n1,2\n3,4",
        "a,b\r\n1,2\r\n3,4\r\n",
        "a,b\r1,2\r3,4\r",
        "\n\na,b\n\n1,2\r\n\r\n\r3,4\n\n",
        "\u{feff}a,b\n1,2\n3,4\n",
    ] {
        assert_eq!(decode(input).unwrap(), ab, "{input:?}");
    }
    // A quoted empty field is a record, not an empty line.
    assert_eq!(
        decode("x\n\"\"\n\nv\n").unwrap(),
        table(&["x"], &[&[""], &["v"]])
    );
    // Values stay strings, and spaces are kept.
    assert_eq!(
        decode("n, f ,b\n1,1.5 ,true\n").unwrap(),
        table(&["n", " f ", "b"], &[&["1", "1.5 ", "true"]])
    );
}

#[test]
fn malformed_input_is_corrupt() {
    for (input, message) in [
        ("a,a\n1,2\n", "csv: duplicate column name"),
        (",\n1,2\n", "csv: duplicate column name"),
        ("a,b\n1\n", "csv: row has the wrong number of fields"),
        ("a,b\n1,2,3\n", "csv: row has the wrong number of fields"),
        (
            "a,b\n1,2\n\"x\"\n",
            "csv: row has the wrong number of fields",
        ),
        ("a,b\n1,x\"y\n", "csv: quote inside an unquoted field"),
        ("a,b\"\n", "csv: quote inside an unquoted field"),
        ("a,b\n1,\"2\n", "csv: unterminated quoted field"),
        ("a,b\n1,\"2\"x\n", "csv: text after a closing quote"),
    ] {
        match decode(input) {
            Err(Error::Corrupt(got)) => assert_eq!(got, message, "{input:?}"),
            other => panic!("{input:?}: {other:?}"),
        }
    }
    // Not UTF-8: Windows-1252, as Excel writes "CSV" in a Western locale.
    let ansi = b"nome;cidade\r\nJo\xe3o;S\xe3o Paulo\r\n";
    assert_eq!(CsvProbe.probe(ansi), Confidence::Weak);
    assert_eq!(
        decode(ansi).unwrap(),
        support::parse_json(r#"[{"nome": "João", "cidade": "São Paulo"}]"#)
    );
    assert!(matches!(
        decode(b"\xff\xfea\0,\0b"),
        Err(Error::Corrupt("csv: invalid UTF-16"))
    ));
}

#[test]
fn encoder_would_lose_data() {
    let row = map(&[("a", string("1")), ("b", string("2"))]);
    let cases = [
        (string("x"), "csv: the top level must be a list of rows"),
        (row.clone(), "csv: the top level must be a list of rows"),
        (Value::Null, "csv: the top level must be a list of rows"),
        (Value::Array(vec![string("x")]), "csv: rows must be maps"),
        (
            Value::Array(vec![row.clone(), Value::Array(vec![])]),
            "csv: rows must be maps",
        ),
        (
            Value::Array(vec![map(&[]), map(&[])]),
            "csv: rows have no columns",
        ),
        (
            Value::Array(vec![map(&[("a", string("1")), ("a", string("2"))])]),
            "csv: duplicate column name",
        ),
        (
            Value::Array(vec![row.clone(), map(&[("a", string("1"))])]),
            "csv: rows have different columns",
        ),
        (
            Value::Array(vec![
                row.clone(),
                map(&[("a", string("1")), ("b", string("2")), ("c", string("3"))]),
            ]),
            "csv: rows have different columns",
        ),
        (
            Value::Array(vec![
                row.clone(),
                map(&[("a", string("1")), ("c", string("2"))]),
            ]),
            "csv: rows have different columns",
        ),
        (
            Value::Array(vec![
                row.clone(),
                map(&[("a", string("1")), ("a", string("2"))]),
            ]),
            "csv: rows have different columns",
        ),
        (
            Value::Array(vec![map(&[("a", string("1")), ("b", Value::Null)])]),
            "csv: null",
        ),
        (
            Value::Array(vec![map(&[("a", Value::Array(vec![]))])]),
            "csv: nested values",
        ),
        (
            Value::Array(vec![map(&[("a", map(&[("x", string("1"))]))])]),
            "csv: nested values",
        ),
    ];
    for (value, message) in cases {
        match encode(&value) {
            Err(Error::WouldLoseData(got)) => assert_eq!(got, message, "{value:?}"),
            other => panic!("{value:?}: {other:?}"),
        }
    }
}

#[test]
fn encoding_an_image_is_a_class_mismatch() {
    let image = Image::new(ImageBuffer::rgba8(1, 1, vec![0; 4]).unwrap());
    let err = CsvEncoder
        .encode(&Object::Image(image), &EncodeOptions::default())
        .unwrap_err();
    assert!(matches!(
        err,
        Error::ClassMismatch {
            from: Class::Image,
            to: Class::Data
        }
    ));
}

#[test]
fn encodes_scalars_as_text() {
    let value = Value::Array(vec![map(&[
        ("s", string("text")),
        ("i", Value::Int(-42)),
        ("max", Value::Int(i64::MAX)),
        ("f", Value::Float(1.0)),
        ("e", Value::Float(1e16)),
        ("small", Value::Float(1.5e-7)),
        ("t", Value::Bool(true)),
        ("n", Value::Bool(false)),
        ("d", Value::DateTime("1979-05-27T07:32:00Z".into())),
    ])]);
    assert_eq!(
        String::from_utf8(encode(&value).unwrap()).unwrap(),
        "s,i,max,f,e,small,t,n,d\r\n\
         text,-42,9223372036854775807,1.0,1e+16,1.5e-07,true,false,1979-05-27T07:32:00Z\r\n"
    );
}

#[test]
fn columns_follow_the_first_row() {
    let value = Value::Array(vec![
        map(&[("b", string("1")), ("a", string("2"))]),
        map(&[("a", string("3")), ("b", string("4"))]),
    ]);
    assert_eq!(encode(&value).unwrap(), b"b,a\r\n1,2\r\n4,3\r\n");
    assert_eq!(encode(&Value::Array(Vec::new())).unwrap(), b"");
}

#[test]
fn quotes_only_where_needed() {
    let cases = [
        (
            table(&["a", "b"], &[&["x,y", "say \"hi\""], &["l1\nl2", "c\rr"]]),
            "a,b\r\n\"x,y\",\"say \"\"hi\"\"\"\r\n\"l1\nl2\",\"c\rr\"\r\n",
        ),
        // Empty fields are bare, except alone on a row, which would be a blank line.
        (table(&["a", "b"], &[&["", ""]]), "a,b\r\n,\r\n"),
        (table(&["a"], &[&[""], &["x"]]), "a\r\n\"\"\r\nx\r\n"),
        (table(&[""], &[&["x"]]), "\"\"\r\nx\r\n"),
        // Leading and trailing whitespace, unlike Python.
        (
            table(&["a", "b"], &[&[" x", "y\t"], &["in side", "\u{a0}"]]),
            "a,b\r\n\" x\",\"y\t\"\r\nin side,\"\u{a0}\"\r\n",
        ),
        // `;` and tab in the header would change the detected delimiter; a
        // leading U+FEFF would be skipped as a BOM. Data fields keep them bare.
        (
            table(&["\u{feff}a;b", "c\td"], &[&["1;2", "3\t4"]]),
            "\"\u{feff}a;b\",\"c\td\"\r\n1;2,3\t4\r\n",
        ),
    ];
    for (value, expected) in cases {
        let ours = encode(&value).unwrap();
        assert_eq!(String::from_utf8(ours).unwrap(), expected);
        assert_round_trips(&value, expected);
    }
}

/// Every prefix decodes or is `Corrupt`; a decoded prefix holds the full
/// file's rows up to its last one, which may be cut, and round-trips.
///
/// The 50 KB export takes every prefix of its first 4 KB, which already holds
/// its doubled quotes, quoted line breaks and multi-byte characters, and every
/// 499th after: all 50 000 take five minutes in a debug build.
#[test]
fn every_prefix_decodes_or_is_corrupt() {
    for name in FIXTURES {
        let file = source(name);
        let full = decode(&file).unwrap();
        let full = rows(&full);
        let lens = (0..file.len()).filter(|len| name != "export" || *len < 4096 || len % 499 == 0);
        for len in lens {
            match decode(&file[..len]) {
                Ok(value) => {
                    let got = rows(&value);
                    assert!(got.len() <= full.len(), "{name}: prefix {len}");
                    let whole = got.len().saturating_sub(1);
                    assert!(got[..whole] == full[..whole], "{name}: prefix {len}");
                    assert_round_trips(&value, &format!("{name}: prefix {len}"));
                }
                Err(Error::Corrupt(_)) => {}
                Err(err) => panic!("{name}: prefix {len}: {err}"),
            }
        }
    }
}

/// 256 single-byte flips per fixture, at positions and masks from a fixed
/// LCG. Whatever decodes must round-trip.
#[test]
fn bit_flips_never_panic_and_what_decodes_round_trips() {
    let mut state = 0x2026_1215_u64;
    let mut next = move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize
    };
    for name in FIXTURES {
        let file = source(name);
        let mut flipped = file.clone();
        for _ in 0..256 {
            let at = next() % file.len();
            let mask = (next() % 255 + 1) as u8;
            flipped[at] ^= mask;
            match decode(&flipped) {
                Ok(value) => assert_round_trips(&value, &format!("{name}: flip {at} ^ {mask:#x}")),
                Err(Error::Corrupt(_) | Error::UnsupportedFeature(_)) => {}
                Err(err) => panic!("{name}: flip {at} ^ {mask:#x}: {err}"),
            }
            flipped[at] = file[at];
        }
    }
}

#[test]
fn the_node_limit_counts_the_array_names_rows_and_fields() {
    let file = source("simple");
    // 1 array + 4 header names + 4 rows of (1 map + 4 fields).
    let nodes = 1 + 4 + 4 * 5;
    let limits = |max_data_nodes| Limits {
        max_data_nodes,
        ..Limits::default()
    };
    assert!(decode_with(&file, &limits(nodes)).is_ok());
    assert!(matches!(
        decode_with(&file, &limits(nodes - 1)),
        Err(Error::LimitExceeded("data nodes"))
    ));
    // A huge header is stopped while it is read.
    let wide = ",".repeat(1 << 20);
    assert!(matches!(
        decode_with(wide.as_bytes(), &limits(1000)),
        Err(Error::LimitExceeded("data nodes"))
    ));
}

#[test]
fn other_limits() {
    let file = source("simple");
    let input = Limits {
        max_input_bytes: file.len() - 1,
        ..Limits::default()
    };
    assert!(matches!(
        decode_with(&file, &input),
        Err(Error::LimitExceeded("input bytes"))
    ));
    let depth = Limits {
        max_data_depth: 1,
        ..Limits::default()
    };
    assert!(matches!(
        decode_with(&file, &depth),
        Err(Error::LimitExceeded("data depth"))
    ));
    assert_eq!(
        decode_with(b"a,b\n", &depth).unwrap(),
        Value::Array(Vec::new())
    );
}

#[test]
fn column_names_repeated_per_row_are_bounded() {
    // A 1000-byte name over 2000 one-byte rows would copy 2 MB of keys from
    // a 5 KB input: the copies may total at most max_input_bytes.
    let input = format!("{}\n{}", "k".repeat(1000), "v\n".repeat(2000));
    let limits = Limits {
        max_input_bytes: 1 << 20,
        ..Limits::default()
    };
    assert!(matches!(
        decode_with(input.as_bytes(), &limits),
        Err(Error::LimitExceeded("csv: repeated column names"))
    ));
    assert!(decode(&input).is_ok());
}

/// Writes our encoder's output for every fixture, for Python's csv.reader:
///
/// ```text
/// cargo test -p primateria-format-csv --test oracle -- --ignored write_encoded_fixtures
/// python formats/csv/fixtures.py check <the directory it prints>
/// ```
#[test]
#[ignore]
fn write_encoded_fixtures() {
    let dir = std::env::temp_dir().join("primateria-csv-check");
    std::fs::create_dir_all(&dir).unwrap();
    for name in FIXTURES {
        let ours = encode(&decode(source(name)).unwrap()).unwrap();
        std::fs::write(dir.join(format!("csv-{name}.csv.primateria")), ours).unwrap();
    }
    println!("{}", dir.display());
}

#[test]
fn utf16_with_a_bom_reads_like_utf8() {
    // Excel's "Unicode text": UTF-16LE with a BOM, tab-separated, CRLF.
    let text = "nome\tvalor\r\nJoão\t\"1,50\"\r\nZoë\t😀\r\n";
    let le: Vec<u8> = [0xFF, 0xFE]
        .into_iter()
        .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let be: Vec<u8> = [0xFE, 0xFF]
        .into_iter()
        .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
        .collect();
    let expected = table(&["nome", "valor"], &[&["João", "1,50"], &["Zoë", "😀"]]);
    for input in [&le, &be] {
        assert_eq!(decode(input).unwrap(), expected);
        assert_eq!(CsvProbe.probe(input), Confidence::Weak);
    }
}
