//! TSV: the CSV decoder and encoder with the delimiter fixed to tab.

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Limits, Object, Probe, Value,
};
use primateria_format_csv::{CsvProbe, TsvDecoder, TsvEncoder, TsvProbe};

fn decode(input: &[u8]) -> Value<'static> {
    let object = TsvDecoder
        .decode(input, &DecodeContext::new(&Limits::default()))
        .unwrap();
    object.as_data().unwrap().clone().into_owned()
}

fn row(pairs: &[(&'static str, &'static str)]) -> Value<'static> {
    Value::Map(
        pairs
            .iter()
            .map(|&(k, v)| (k.into(), Value::String(v.into())))
            .collect(),
    )
}

#[test]
fn tab_is_the_delimiter_even_when_commas_outnumber_tabs() {
    let value = decode(b"name\tcity, state\nAna\tRio, RJ\r\n");
    assert_eq!(
        value,
        Value::Array(vec![row(&[("name", "Ana"), ("city, state", "Rio, RJ")])])
    );
}

#[test]
fn quoted_fields_hold_tabs_and_newlines() {
    let value = decode(b"a\tb\n\"x\ty\"\t\"line\nbreak\"\n");
    assert_eq!(
        value,
        Value::Array(vec![row(&[("a", "x\ty"), ("b", "line\nbreak")])])
    );
}

#[test]
fn encodes_excel_tab_and_reads_back() {
    let value = Value::Array(vec![
        row(&[("name", "Ana"), ("note", "a\tb"), ("x,y", "1,2")]),
        row(&[("name", "Bo"), ("note", "say \"hi\""), ("x,y", "")]),
    ]);
    let bytes = TsvEncoder
        .encode(&Object::Data(value.clone()), &EncodeOptions::default())
        .unwrap();
    assert_eq!(
        bytes,
        b"name\tnote\t\"x,y\"\r\nAna\t\"a\tb\"\t1,2\r\nBo\t\"say \"\"hi\"\"\"\t\r\n"
    );
    assert_eq!(decode(&bytes), value);
    assert_eq!(TsvProbe.probe(&bytes), Confidence::Weak);
}

#[test]
fn tsv_probe_wants_tabs_csv_probe_takes_both() {
    let tsv = b"a\tb\n1\t2\n";
    let csv = b"a,b\n1,2\n";
    assert_eq!(TsvProbe.probe(tsv), Confidence::Weak);
    assert_eq!(TsvProbe.probe(csv), Confidence::No);
    assert_eq!(
        TsvProbe.probe(b"pre\xe7o\tobs\r\n1\tok\r\n"),
        Confidence::Weak
    );
    assert_eq!(CsvProbe.probe(tsv), Confidence::Weak);
    assert_eq!(CsvProbe.probe(csv), Confidence::Weak);
}
