//! OpenDocument files as LibreOffice 24.2 and pandoc 3.4 save them:
//! `ods-libreoffice.ods` is LibreOffice's spreadsheet of the CSV behind
//! `xlsx-libreoffice.xlsx`; `odt-pandoc.odt` is pandoc's text document of the
//! Markdown behind `docx-pandoc.docx`; `odt-libreoffice.odt` is LibreOffice's
//! text document of this crate's DOCX of `odt-pandoc.odt`.

use primateria_core::{
    Block, Confidence, DecodeContext, Decoder, Document, EncodeOptions, Encoder, Error, Inline,
    Limits, Object, Probe, Value,
};
use primateria_format_office::{
    DocxDecoder, DocxProbe, OdsDecoder, OdsEncoder, OdsProbe, OdtDecoder, OdtProbe, XlsxProbe,
};

const ODS: &[u8] = include_bytes!("fixtures/ods-libreoffice.ods");
const ODT_PANDOC: &[u8] = include_bytes!("fixtures/odt-pandoc.odt");
const ODT_LIBREOFFICE: &[u8] = include_bytes!("fixtures/odt-libreoffice.odt");

fn decode(decoder: &dyn Decoder, input: &[u8]) -> Object<'static> {
    match decoder.decode(input, &DecodeContext::new(&Limits::default())) {
        Ok(Object::Data(value)) => Object::Data(value.into_owned()),
        Ok(Object::Document(document)) => Object::Document(document),
        other => panic!("{other:?}"),
    }
}

fn document(decoder: &dyn Decoder, input: &[u8]) -> Document {
    match decode(decoder, input) {
        Object::Document(document) => document,
        other => panic!("{other:?}"),
    }
}

fn s(text: &str) -> Value<'static> {
    Value::String(text.to_owned().into())
}

fn date(text: &str) -> Value<'static> {
    Value::DateTime(text.to_owned().into())
}

#[test]
fn a_libreoffice_spreadsheet_keeps_its_types() {
    let Object::Data(Value::Array(rows)) = decode(&OdsDecoder, ODS) else {
        panic!()
    };
    let row = |cells: [(&str, Value<'static>); 5]| {
        Value::Map(
            cells
                .into_iter()
                .map(|(k, v)| (k.to_owned().into(), v))
                .collect(),
        )
    };
    assert_eq!(
        rows,
        [
            row([
                ("Nome", s("João")),
                ("Nascimento", date("2024-05-01")),
                ("Saldo", Value::Float(1234.5)),
                ("Ativo", Value::Bool(true)),
                ("Quando", date("2024-05-01T18:30:00")),
            ]),
            row([
                ("Nome", s("Zé")),
                ("Nascimento", date("1999-12-31")),
                ("Saldo", Value::Int(-7)),
                ("Ativo", Value::Bool(false)),
                ("Quando", date("12:00:00")),
            ]),
            row([
                ("Nome", s("Vírgula, aspas \"x\"")),
                ("Nascimento", s("")),
                ("Saldo", Value::Float(0.001)),
                ("Ativo", s("")),
                ("Quando", s("")),
            ]),
        ]
    );
}

#[test]
fn a_pandoc_text_document_reads_as_its_docx_does() {
    let odt = document(&OdtDecoder, ODT_PANDOC).blocks;
    let docx = document(&DocxDecoder, include_bytes!("fixtures/docx-pandoc.docx")).blocks;
    assert_eq!(odt.len(), docx.len());
    for (i, (odt, docx)) in odt.iter().zip(&docx).enumerate() {
        // pandoc's ODT table heading style is bold; its DOCX one is not.
        if i != 10 {
            assert_eq!(odt, docx, "block {i}");
        }
    }
    let cell = |t: &str| vec![Inline::Text(t.to_owned())];
    let strong = |t: &str| vec![Inline::Strong(cell(t))];
    assert_eq!(
        odt[10],
        Block::Table {
            header: true,
            rows: vec![
                vec![strong("Col A"), strong("Col B")],
                vec![cell("1"), cell("2")]
            ]
        }
    );
}

#[test]
fn libreoffice_keeps_what_our_docx_holds() {
    // Lists continued across a paragraph and restarted at 3, the rule as a
    // bordered paragraph, quotes and code by style.
    assert_eq!(
        document(&OdtDecoder, ODT_LIBREOFFICE),
        document(&OdtDecoder, ODT_PANDOC)
    );
}

#[test]
fn probes_tell_the_packages_apart() {
    assert_eq!(OdsProbe.probe(ODS), Confidence::Certain);
    assert_eq!(OdtProbe.probe(ODS), Confidence::No);
    for odt in [ODT_PANDOC, ODT_LIBREOFFICE] {
        assert_eq!(OdtProbe.probe(odt), Confidence::Certain);
        assert_eq!(OdsProbe.probe(odt), Confidence::No);
        assert_eq!(DocxProbe.probe(odt), Confidence::No);
        assert_eq!(XlsxProbe.probe(odt), Confidence::No);
    }
    let docx = include_bytes!("fixtures/docx-pandoc.docx");
    assert_eq!(OdtProbe.probe(docx), Confidence::No);
    assert_eq!(OdsProbe.probe(b"PK\x03\x04 truncated"), Confidence::No);
    assert!(OdsDecoder
        .decode(
            b"PK\x03\x04 truncated",
            &DecodeContext::new(&Limits::default())
        )
        .is_err());
}

fn ods(value: Value<'static>) -> Result<Vec<u8>, Error> {
    OdsEncoder.encode(&Object::Data(value), &EncodeOptions::default())
}

fn row(cells: &[(&str, Value<'static>)]) -> Value<'static> {
    Value::Map(
        cells
            .iter()
            .map(|(k, v)| ((*k).to_owned().into(), v.clone()))
            .collect(),
    )
}

#[test]
fn spreadsheets_round_trip_with_their_types() {
    let rows = Value::Array(vec![
        row(&[
            ("text", s("  two  spaces\tand a tab\nsecond line")),
            ("int", Value::Int(-7)),
            ("float", Value::Float(1e20)),
            ("bool", Value::Bool(true)),
            ("date", date("1899-12-30")),
            ("at", date("2024-05-01T18:30:00.25")),
            ("time", date("23:59:59.5")),
            ("empty", Value::Null),
        ]),
        row(&[
            ("text", s("Pão & <b>")),
            ("int", Value::Int(1 << 53)),
            ("float", Value::Float(0.1)),
            ("bool", Value::Bool(false)),
            ("date", date("2024-05-01")),
            ("at", date("2024-05-01T07:00:00")),
            ("time", date("08:15:00")),
            ("empty", Value::Null),
        ]),
    ]);
    let file = ods(rows.clone()).unwrap();
    assert_eq!(OdsProbe.probe(&file), Confidence::Certain);
    // An empty cell reads as "", as in CSV.
    let Value::Array(mut expected) = rows.clone() else {
        panic!()
    };
    for row in &mut expected {
        let Value::Map(cells) = row else { panic!() };
        cells.last_mut().unwrap().1 = s("");
    }
    assert_eq!(
        decode(&OdsDecoder, &file),
        Object::Data(Value::Array(expected))
    );
    assert_eq!(ods(rows).unwrap(), file);
    // LibreOffice's own spreadsheet comes back the same through ours.
    let libreoffice = decode(&OdsDecoder, ODS);
    let Object::Data(value) = &libreoffice else {
        panic!()
    };
    assert_eq!(
        decode(&OdsDecoder, &ods(value.clone()).unwrap()),
        libreoffice
    );
}

#[test]
fn what_spreadsheets_cannot_hold_is_text() {
    let rows = Value::Map(vec![(
        "Big".into(),
        Value::Array(vec![row(&[
            ("int", Value::Int((1 << 53) + 1)),
            ("zoned", date("2024-05-01T18:30:00Z")),
        ])]),
    )]);
    assert_eq!(
        decode(&OdsDecoder, &ods(rows).unwrap()),
        Object::Data(Value::Array(vec![row(&[
            ("int", s("9007199254740993")),
            ("zoned", s("2024-05-01T18:30:00Z")),
        ])]))
    );
}

#[test]
fn ods_refusals() {
    let lose = |value: Value<'static>| matches!(ods(value), Err(Error::WouldLoseData(_)));
    let sheet = |name: &str| Value::Map(vec![(name.to_owned().into(), Value::Array(Vec::new()))]);
    assert!(lose(s("x")));
    assert!(lose(Value::Map(Vec::new())));
    for name in ["", "a/b", "'quoted'", "a[1]"] {
        assert!(lose(sheet(name)), "{name:?}");
    }
    assert!(lose(Value::Map(vec![
        ("S".into(), Value::Array(Vec::new())),
        ("s".into(), Value::Array(Vec::new())),
    ])));
    assert!(lose(Value::Array(vec![row(&[(
        "a",
        Value::Array(Vec::new())
    )])])));
    assert!(lose(Value::Array(vec![row(&[(
        "a",
        Value::Float(f64::NAN)
    )])])));
    assert!(lose(Value::Array(vec![row(&[("a", s("bell\u{7}"))])])));
    assert!(lose(Value::Array(vec![
        row(&[("a", Value::Int(1))]),
        row(&[("b", Value::Int(1))]),
    ])));
}
