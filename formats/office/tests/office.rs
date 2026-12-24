//! XLSX and DOCX fixtures laid out as Excel and Word save them (written by
//! `make_fixtures.py`), and what the decoders refuse. A real Word document
//! (NVIDIA's FrameView SDK licence, 145 paragraphs and numbered sections) was
//! also converted to Markdown, HTML and text when this crate was written.

use primateria_core::{
    Align, Block, Confidence, DecodeContext, Decoder, Document, Error, Inline, Limits, Object,
    Probe, Span, Table, Value,
};
use primateria_core::{EncodeOptions, Encoder};
use primateria_format_office::{
    DocxDecoder, DocxEncoder, DocxProbe, XlsxDecoder, XlsxEncoder, XlsxProbe,
};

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
    // A cell's two paragraphs join with a line break; no look or repeat: no header.
    assert_eq!(
        blocks[6],
        Block::Table(Table::new(
            false,
            vec![
                vec![
                    vec![text("A")],
                    vec![text("B"), Inline::HardBreak, text("b2")]
                ],
                vec![vec![text("1")], vec![text("2")]],
            ]
        ))
    );
    // The text box is left out, so the next block is the heading.
    assert_eq!(
        blocks[7],
        Block::Heading {
            level: 2,
            content: vec![text("Subtítulo")]
        }
    );
    assert_eq!(blocks.len(), 8);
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
    let cell = |t: &str| vec![text(t)];
    assert_eq!(
        blocks[10],
        Block::Table(Table::new(
            true,
            vec![
                vec![cell("Col A"), cell("Col B")],
                vec![cell("1"), cell("2")]
            ]
        ))
    );
    assert_eq!(
        blocks[11],
        Block::Heading {
            level: 3,
            content: vec![text("Fim")]
        }
    );
}

/// `docx-merged-libreoffice.docx` is an HTML table with `colspan` and
/// `rowspan`, saved as DOCX by LibreOffice Writer 24.2.
#[test]
fn merged_cells_keep_the_columns() {
    let blocks = document(include_bytes!("fixtures/docx-merged-libreoffice.docx")).blocks;
    let table = blocks.iter().find(|block| matches!(block, Block::Table(_)));
    let row = |cells: [&str; 4]| -> Vec<Vec<Inline>> {
        cells
            .into_iter()
            .map(|cell| match cell {
                "" => Vec::new(),
                text => vec![Inline::Text(text.into())],
            })
            .collect()
    };
    let mut expected = Table::new(
        true,
        vec![
            row(["Item", "Jan", "Fev", "Total"]),
            row(["A", "sem venda", "", "0"]),
            row(["B", "1", "2", "3"]),
            row(["", "4", "5", "9"]),
        ],
    );
    // The "0" of the last column is on the right, and the rest of it on the left.
    expected.align = vec![Some(Align::Left); 3];
    expected.spans = vec![
        Span {
            row: 1,
            column: 1,
            rows: 1,
            columns: 2,
        },
        Span {
            row: 2,
            column: 0,
            rows: 2,
            columns: 1,
        },
    ];
    let expected = Block::Table(expected);
    assert_eq!(table, Some(&expected));
    let document = Document {
        blocks: vec![expected.clone()],
    };
    let written = DocxEncoder
        .encode(&Object::Document(document), &EncodeOptions::default())
        .unwrap();
    assert_eq!(crate::document(&written).blocks, [expected]);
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

fn encode(encoder: &dyn Encoder, object: Object<'_>) -> Result<Vec<u8>, Error> {
    encoder.encode(&object, &EncodeOptions::default())
}

#[test]
fn workbooks_round_trip() {
    // The people sheet minus its error cell and big float, which come back as text.
    let Value::Array(mut rows) = data(PEOPLE).unwrap() else {
        panic!()
    };
    rows.truncate(3);
    for row in &mut rows {
        let Value::Map(cells) = row else { panic!() };
        cells.retain(|(key, _)| key != "E");
    }
    let original = Value::Array(rows);
    let xlsx = encode(&XlsxEncoder, Object::Data(original.clone())).unwrap();
    assert_eq!(XlsxProbe.probe(&xlsx), Confidence::Certain);
    assert_eq!(data(&xlsx).unwrap(), original);
    // Several sheets stay a map; the same input writes the same bytes.
    let Value::Map(sheets) = data(TWO_SHEETS).unwrap() else {
        panic!()
    };
    let two = Value::Map(sheets);
    let first = encode(&XlsxEncoder, Object::Data(two.clone())).unwrap();
    assert_eq!(data(&first).unwrap(), two);
    assert_eq!(encode(&XlsxEncoder, Object::Data(two)).unwrap(), first);
}

#[test]
fn column_names_repeated_per_row_are_bounded() {
    // A 1000-byte name over 1200 rows would copy 1.2 MB of names from a file
    // of a few KB: over all the sheets they may total max_input_bytes.
    let limits = Limits {
        max_input_bytes: 1 << 20,
        ..Limits::default()
    };
    let name = "k".repeat(1000);
    let sheet = || {
        Value::Array(vec![
            Value::Map(vec![(name.clone().into(), Value::Int(1))]);
            600
        ])
    };
    let two = Value::Map(vec![("A".into(), sheet()), ("B".into(), sheet())]);
    let one = encode(&XlsxEncoder, Object::Data(sheet())).unwrap();
    let two = encode(&XlsxEncoder, Object::Data(two)).unwrap();
    assert!(XlsxDecoder
        .decode(&one, &DecodeContext::new(&limits))
        .is_ok());
    assert!(matches!(
        XlsxDecoder.decode(&two, &DecodeContext::new(&limits)),
        Err(Error::LimitExceeded("office: repeated column names"))
    ));
    assert!(data(&two).is_ok());
}

#[test]
fn a_shared_text_used_by_many_cells_is_bounded() {
    // The file holds the 1000 bytes once; 1200 cells would copy 1.2 MB of them.
    let limits = Limits {
        max_input_bytes: 1 << 20,
        ..Limits::default()
    };
    let workbook = |rows| {
        let row = Value::Map(vec![("k".into(), s(&"v".repeat(1000)))]);
        encode(&XlsxEncoder, Object::Data(Value::Array(vec![row; rows]))).unwrap()
    };
    assert!(XlsxDecoder
        .decode(&workbook(1000), &DecodeContext::new(&limits))
        .is_ok());
    assert!(matches!(
        XlsxDecoder.decode(&workbook(1200), &DecodeContext::new(&limits)),
        Err(Error::LimitExceeded("office: cell text"))
    ));
    assert!(data(&workbook(1200)).is_ok());
}

#[test]
fn workbook_cells_excel_cannot_type_come_back_as_text() {
    let row = |cells: Vec<(&str, Value<'static>)>| {
        Value::Array(vec![Value::Map(
            cells
                .into_iter()
                .map(|(k, v)| (k.to_owned().into(), v))
                .collect(),
        )])
    };
    let input = row(vec![
        ("big", Value::Int(9_007_199_254_740_993)),
        ("zoned", date("2024-05-01T18:30:00Z")),
        ("old", date("1899-01-01")),
        ("control", s("a\u{1}_x0041_")),
        ("null", Value::Null),
    ]);
    let xlsx = encode(&XlsxEncoder, Object::Data(input)).unwrap();
    let back = data(&xlsx).unwrap();
    assert_eq!(
        back,
        row(vec![
            ("big", s("9007199254740993")),
            ("zoned", s("2024-05-01T18:30:00Z")),
            ("old", s("1899-01-01")),
            ("control", s("a\u{1}_x0041_")),
            ("null", s("")),
        ])
    );
}

#[test]
fn workbook_refusals() {
    let lose = |value: Value<'static>| {
        matches!(
            encode(&XlsxEncoder, Object::Data(value)),
            Err(Error::WouldLoseData(_))
        )
    };
    let one = |k: &str, v: Value<'static>| Value::Map(vec![(k.to_owned().into(), v)]);
    assert!(lose(s("not rows")));
    assert!(lose(Value::Array(vec![s("not a map")])));
    assert!(lose(Value::Array(vec![one("a", Value::Float(f64::NAN))])));
    assert!(lose(Value::Array(vec![one("a", Value::Array(vec![]))])));
    assert!(lose(Value::Array(vec![
        one("a", Value::Int(1)),
        one("b", Value::Int(1))
    ])));
    assert!(lose(Value::Map(vec![(
        "bad/name".into(),
        Value::Array(vec![])
    )])));
    assert!(lose(Value::Map(vec![
        ("S".into(), Value::Array(vec![])),
        ("s".into(), Value::Array(vec![]))
    ])));
    assert!(matches!(
        encode(&XlsxEncoder, Object::Document(Document::default())),
        Err(Error::ClassMismatch { .. })
    ));
}

#[test]
fn documents_round_trip() {
    for fixture in [
        REPORT,
        include_bytes!("fixtures/docx-pandoc.docx").as_slice(),
    ] {
        let original = document(fixture);
        let docx = encode(&DocxEncoder, Object::Document(original.clone())).unwrap();
        assert_eq!(DocxProbe.probe(&docx), Confidence::Certain);
        assert_eq!(document(&docx), original);
    }
    // Titles, images, empty items and an empty document.
    let text = |t: &str| Inline::Text(t.to_owned());
    let original = Document {
        blocks: vec![Block::Paragraph(vec![
            Inline::Link {
                url: "https://a.example/".into(),
                title: "A title".into(),
                content: vec![text("a")],
            },
            text(" "),
            Inline::Image {
                url: "https://a.example/i.png".into(),
                title: String::new(),
                alt: vec![text("alt")],
                width: None,
                height: None,
            },
        ])],
    };
    let back = document(&encode(&DocxEncoder, Object::Document(original)).unwrap());
    assert_eq!(
        back.blocks,
        [Block::Paragraph(vec![
            Inline::Link {
                url: "https://a.example/".into(),
                title: "A title".into(),
                content: vec![text("a")]
            },
            text(" "),
            Inline::Link {
                url: "https://a.example/i.png".into(),
                title: String::new(),
                content: vec![text("alt")]
            },
        ])]
    );
    let empty = encode(&DocxEncoder, Object::Document(Document::default())).unwrap();
    assert_eq!(document(&empty), Document::default());
}

#[test]
fn document_refusals() {
    let lose = |blocks: Vec<Block>| {
        matches!(
            encode(&DocxEncoder, Object::Document(Document { blocks })),
            Err(Error::WouldLoseData(_))
        )
    };
    assert!(lose(vec![Block::Paragraph(vec![Inline::Text(
        "bell \u{7}".into()
    )])]));
    let mut deep = Block::Paragraph(vec![Inline::Text("deep".into())]);
    for _ in 0..10 {
        deep = Block::List {
            start: None,
            tight: true,
            items: vec![vec![deep]],
        };
    }
    assert!(lose(vec![deep]));
}
