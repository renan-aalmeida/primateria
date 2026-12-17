//! The CommonMark 0.31.2 spec examples: Markdown through `MarkdownDecoder` and
//! `HtmlEncoder`, compared with the spec's HTML. Raw HTML is escaped by design,
//! so its examples fail; the floor below keeps the rest from regressing.

use std::borrow::Cow;

use primateria_core::{DecodeContext, Decoder, EncodeOptions, Encoder, Limits, Object, Value};
use primateria_format_html::{HtmlDecoder, HtmlEncoder};
use primateria_format_json::JsonDecoder;
use primateria_format_markdown::{MarkdownDecoder, MarkdownEncoder};

/// Examples that pass today; raise it when the parser improves.
const FLOOR: usize = 580;

fn field<'a, 'v>(example: &'a [(Cow<'v, str>, Value<'v>)], name: &str) -> &'a Value<'v> {
    &example.iter().find(|(key, _)| key == name).expect(name).1
}

fn text<'a>(value: &'a Value<'_>) -> &'a str {
    match value {
        Value::String(s) => s,
        other => panic!("{other:?}"),
    }
}

/// The HTML between `<body>\n` and `</body>`.
fn body(page: &str) -> &str {
    let start = page.find("<body>\n").expect("body") + "<body>\n".len();
    let end = page.rfind("</body>").expect("end of body");
    &page[start..end]
}

#[test]
fn spec_examples() {
    let ctx = DecodeContext::new(&Limits::default());
    let json = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/spec/spec.json"))
        .expect("spec.json");
    let Ok(Object::Data(Value::Array(examples))) = JsonDecoder.decode(&json, &ctx) else {
        panic!("spec.json is not an array");
    };
    let mut failed: Vec<(i64, String)> = Vec::new();
    for example in &examples {
        let Value::Map(example) = example else {
            panic!("{example:?}")
        };
        let markdown = text(field(example, "markdown"));
        let expected = text(field(example, "html"));
        let Value::Int(number) = field(example, "example") else {
            panic!("example number")
        };
        let document = MarkdownDecoder
            .decode(markdown.as_bytes(), &ctx)
            .expect("decode");
        let page = HtmlEncoder
            .encode(&document, &EncodeOptions::default())
            .expect("encode");
        let page = String::from_utf8(page).expect("UTF-8");
        if body(&page) != expected {
            failed.push((*number, text(field(example, "section")).to_string()));
        }
    }
    let passed = examples.len() - failed.len();
    println!(
        "CommonMark spec: {passed} of {} examples pass",
        examples.len()
    );
    for (number, section) in &failed {
        println!("  fails: example {number} ({section})");
    }
    assert!(passed >= FLOOR, "{passed} pass, floor is {FLOOR}");
}

/// Round trips that pass today: Markdown → document → `MarkdownEncoder` →
/// document gives the same document. Raise it when the encoder improves.
const ROUND_TRIP_FLOOR: usize = 652;

#[test]
fn spec_examples_round_trip_through_the_encoder() {
    let ctx = DecodeContext::new(&Limits::default());
    let json = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/spec/spec.json"))
        .expect("spec.json");
    let Ok(Object::Data(Value::Array(examples))) = JsonDecoder.decode(&json, &ctx) else {
        panic!("spec.json is not an array");
    };
    let mut failed = Vec::new();
    for example in &examples {
        let Value::Map(example) = example else {
            panic!("{example:?}")
        };
        let markdown = text(field(example, "markdown"));
        let Value::Int(number) = field(example, "example") else {
            panic!("example number")
        };
        let document = MarkdownDecoder
            .decode(markdown.as_bytes(), &ctx)
            .expect("decode");
        let written = MarkdownEncoder
            .encode(&document, &EncodeOptions::default())
            .expect("encode");
        let again = MarkdownDecoder
            .decode(&written, &ctx)
            .expect("decode again");
        if again != document {
            failed.push(*number);
            if std::env::var_os("ROUND_TRIP_SHOW").is_some() {
                eprintln!(
                    "--- example {number}\n{markdown:?}\n=> {:?}\n{document:?}\n!= {again:?}",
                    String::from_utf8_lossy(&written)
                );
            }
        }
    }
    let passed = examples.len() - failed.len();
    eprintln!(
        "round trip: {passed} of {} pass; failing: {failed:?}",
        examples.len()
    );
    assert!(passed >= ROUND_TRIP_FLOOR, "{passed} < {ROUND_TRIP_FLOOR}");
}

/// Spec examples whose HTML, read back by `HtmlDecoder`, gives the document
/// Markdown gave. The other 31 lose what HTML does not carry: URLs come back
/// percent-encoded, image alt text flat, only the first word of a fence's
/// info string, and runs of spaces collapsed.
const HTML_BACK_FLOOR: usize = 621;

#[test]
fn spec_examples_read_back_from_html() {
    let ctx = DecodeContext::new(&Limits::default());
    let json = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/spec/spec.json"))
        .expect("spec.json");
    let Ok(Object::Data(Value::Array(examples))) = JsonDecoder.decode(&json, &ctx) else {
        panic!("spec.json is not an array");
    };
    let mut failed = Vec::new();
    for example in &examples {
        let Value::Map(example) = example else {
            panic!("{example:?}")
        };
        let markdown = text(field(example, "markdown"));
        let Value::Int(number) = field(example, "example") else {
            panic!("example number")
        };
        let document = MarkdownDecoder
            .decode(markdown.as_bytes(), &ctx)
            .expect("decode");
        let page = HtmlEncoder
            .encode(&document, &EncodeOptions::default())
            .expect("encode");
        let again = HtmlDecoder.decode(&page, &ctx).expect("decode HTML");
        if again != document {
            failed.push(*number);
            if std::env::var_os("HTML_BACK_SHOW").is_some() {
                eprintln!(
                    "--- example {number}\n{markdown:?}\n=> {:?}\n{document:?}\n!= {again:?}",
                    body(&String::from_utf8_lossy(&page))
                );
            }
        }
    }
    let passed = examples.len() - failed.len();
    eprintln!(
        "HTML read-back: {passed} of {} pass; failing: {failed:?}",
        examples.len()
    );
    assert!(passed >= HTML_BACK_FLOOR, "{passed} < {HTML_BACK_FLOOR}");
}
