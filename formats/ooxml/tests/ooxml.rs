//! XLSX and DOCX fixtures laid out as Excel and Word save them (written by
//! `make_fixtures.py`), and what the decoders refuse. A real Word document
//! (NVIDIA's FrameView SDK licence, 145 paragraphs and numbered sections) was
//! also converted to Markdown, HTML and text when this crate was written.

use primateria_core::{
    Block, Confidence, DecodeContext, Decoder, Document, Error, Inline, Limits, Object, Probe,
    Value,
};
use primateria_format_ooxml::{DocxDecoder, DocxProbe, XlsxDecoder, XlsxProbe};

const PEOPLE: &[u8] = include_bytes!("fixtures/xlsx-people.xlsx");
const TWO_SHEETS: &[u8] = include_bytes!("fixtures/xlsx-two-sheets.xlsx");
const DUPLICATE: &[u8] = include_bytes!("fixtures/xlsx-duplicate.xlsx");
const REPORT: &[u8] = include_bytes!("fixtures/docx-report.docx");

fn data(input: &[u8]) -> Result<Value<'_>, Error> {
    match XlsxDecoder.decode(input, &DecodeContext::new(&Limits::default()))? {
        Object::Data(value) => Ok(value),
        other => panic!("{other:?}"),
    }
}

fn document(input: &[u8]) -> Document {
    match DocxDecoder
        .decode(input, &DecodeContext::new(&Limits::default()))
        .unwrap()
    {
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

fn row(cells: [(&str, Value<'static>); 5]) -> Value<'static> {
    Value::Map(
        cells
            .into_iter()
            .map(|(k, v)| (k.to_owned().into(), v))
            .collect(),
    )
}

#[test]
fn a_sheet_reads_like_csv_with_types() {
    let expected = Value::Array(vec![
        row([
            ("Nome", s("João & Cia")),
            ("Nascimento", date("2024-05-01")),
            ("Saldo", Value::Float(1234.5)),
            ("Ativo", Value::Bool(true)),
            ("E", s("")),
        ]),
        row([
            ("Nome", s("Zé")),
            ("Nascimento", date("2024-05-01T18:00:00")),
            ("Saldo", Value::Int(-7)),
            ("Ativo", Value::Bool(false)),
            ("E", s("#DIV/0!")),
        ]),
        row([
            ("Nome", s("Sato")),
            ("Nascimento", date("12:00:00")),
            ("Saldo", Value::Float(1227.5)),
            ("Ativo", s("ok")),
            ("E", s("")),
        ]),
        row([
            ("Nome", s("inline")),
            ("Nascimento", Value::Float(0.001)),
            ("Saldo", Value::Float(12345678901234567890.0)),
            ("Ativo", s("")),
            ("E", s("")),
        ]),
    ]);
    // The empty second sheet is skipped, so the one left is the whole value.
    assert_eq!(data(PEOPLE).unwrap(), expected);
}

#[test]
fn several_sheets_are_a_map_and_1904_dates_count_from_1904() {
    let Value::Map(sheets) = data(TWO_SHEETS).unwrap() else {
        panic!()
    };
    let names: Vec<&str> = sheets.iter().map(|(name, _)| &**name).collect();
    assert_eq!(names, ["Um", "Dois"]);
    let Value::Array(rows) = &sheets[1].1 else {
        panic!()
    };
    assert_eq!(
        rows[0],
        Value::Map(vec![("Nome".into(), date("1904-01-01"))])
    );
}

#[test]
fn a_word_document_reads_as_blocks() {
    let blocks = document(REPORT).blocks;
    let text = |t: &str| Inline::Text(t.to_owned());
    assert_eq!(
        blocks[0],
        Block::Heading {
            level: 1,
            content: vec![text("Relatório anual")]
        }
    );
    assert_eq!(
        blocks[1],
        Block::Paragraph(vec![
            text("Texto com "),
            Inline::Strong(vec![text("negrito")]),
            text(", "),
            Inline::Emphasis(vec![text("itálico")]),
            text(" e "),
            Inline::Strong(vec![Inline::Emphasis(vec![text("ambos")])]),
            text("."),
        ])
    );
    // Field codes and deleted text are left out; a page break is not a line break.
    assert_eq!(
        blocks[2],
        Block::Paragraph(vec![text("Antes7"), Inline::HardBreak, text("depois")])
    );
    assert_eq!(
        blocks[3],
        Block::Paragraph(vec![
            Inline::Link {
                url: "https://example.org/a?b=1&c=2".into(),
                title: String::new(),
                content: vec![text("o site")]
            },
            text("\tfim"),
        ])
    );
    let item = |t: &str| vec![Block::Paragraph(vec![text(t)])];
    let nested = Block::List {
        start: None,
        tight: true,
        items: vec![item("um.um")],
    };
    let mut first = item("um");
    first.push(nested);
    assert_eq!(
        blocks[4],
        Block::List {
            start: Some(3),
            tight: true,
            items: vec![first, item("dois")]
        }
    );
    assert_eq!(
        blocks[5],
        Block::List {
            start: None,
            tight: true,
            items: vec![item("ponto")]
        }
    );
    assert_eq!(blocks[6], Block::Paragraph(vec![text("A | B b2")]));
    assert_eq!(blocks[7], Block::Paragraph(vec![text("1 | 2")]));
    // The text box is left out, so the next block is the heading.
    assert_eq!(
        blocks[8],
        Block::Heading {
            level: 2,
            content: vec![text("Subtítulo")]
        }
    );
    assert_eq!(blocks.len(), 9);
}

#[test]
fn refusals_and_probes() {
    assert!(matches!(
        data(DUPLICATE),
        Err(Error::UnsupportedFeature("xlsx: duplicate column name"))
    ));
    assert!(matches!(
        data(b"PK\x03\x04 not really"),
        Err(Error::Corrupt(_))
    ));
    assert!(matches!(
        data(&REPORT[..REPORT.len() - 30]),
        Err(Error::Corrupt(_))
    ));
    // A Word document is not a workbook.
    assert!(matches!(
        data(REPORT),
        Err(Error::Corrupt("xlsx: missing workbook part"))
    ));
    assert_eq!(XlsxProbe.probe(PEOPLE), Confidence::Certain);
    assert_eq!(XlsxProbe.probe(REPORT), Confidence::No);
    assert_eq!(DocxProbe.probe(REPORT), Confidence::Certain);
    assert_eq!(DocxProbe.probe(PEOPLE), Confidence::No);
    assert_eq!(DocxProbe.probe(b"PK\x03\x04"), Confidence::No);
}

/// `docx-pandoc.docx` is pandoc 3.4's rendering of `docx-pandoc.md`: real
/// Word markup with pandoc's style names.
#[test]
fn a_pandoc_document_keeps_quotes_code_and_rules() {
    let blocks = document(include_bytes!("fixtures/docx-pandoc.docx")).blocks;
    let text = |t: &str| Inline::Text(t.to_owned());
    assert_eq!(
        blocks[6],
        Block::Quote(vec![Block::Paragraph(vec![text(
            "Uma citação em duas linhas."
        )])])
    );
    assert_eq!(
        blocks[7],
        Block::Code {
            info: String::new(),
            text: "fn main() {}".into()
        }
    );
    assert_eq!(
        blocks[8],
        Block::Paragraph(vec![
            text("Linha um"),
            Inline::HardBreak,
            text("linha dois com "),
            Inline::Code("código".into()),
            text("."),
        ])
    );
    assert_eq!(blocks[9], Block::ThematicBreak);
    assert_eq!(
        blocks[12],
        Block::Heading {
            level: 3,
            content: vec![text("Fim")]
        }
    );
}

/// `xlsx-libreoffice.xlsx` is LibreOffice Calc 24.2's import of
/// `xlsx-libreoffice.csv` (US number format), saved as Excel 2007 XML.
#[test]
fn a_libreoffice_workbook_keeps_types_dates_and_times() {
    let Value::Array(rows) = data(include_bytes!("fixtures/xlsx-libreoffice.xlsx")).unwrap() else {
        panic!()
    };
    let first = Value::Map(vec![
        ("Nome".into(), s("João")),
        ("Nascimento".into(), date("2024-05-01")),
        ("Saldo".into(), Value::Float(1234.5)),
        ("Ativo".into(), Value::Bool(true)),
        ("Quando".into(), date("2024-05-01T18:30:00")),
    ]);
    assert_eq!(rows[0], first);
    let Value::Map(second) = &rows[1] else {
        panic!()
    };
    assert_eq!(second[2].1, Value::Int(-7));
    assert_eq!(second[4].1, date("12:00:00"));
    let Value::Map(third) = &rows[2] else {
        panic!()
    };
    assert_eq!(third[0].1, s("Vírgula, aspas \"x\""));
    assert_eq!(third[1].1, s(""));
    assert_eq!(third[2].1, Value::Float(0.001));
    assert_eq!(rows.len(), 3);
}
