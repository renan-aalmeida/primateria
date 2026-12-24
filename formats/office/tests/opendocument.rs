//! OpenDocument files as LibreOffice 24.2 and pandoc 3.4 save them:
//! `ods-libreoffice.ods` is LibreOffice's spreadsheet of the CSV behind
//! `xlsx-libreoffice.xlsx`; `odt-pandoc.odt` is pandoc's text document of the
//! Markdown behind `docx-pandoc.docx`; `odt-libreoffice.odt` is LibreOffice's
//! text document of this crate's DOCX of `odt-pandoc.odt`;
//! `docx-libreoffice.docx` is LibreOffice's DOCX of `odt-pandoc.odt`.

use primateria_core::{
    Align, Block, Confidence, DecodeContext, Decoder, Document, EncodeOptions, Encoder, Error,
    Inline, Limits, Object, Probe, Span, Table, Value,
};
use primateria_format_office::{
    DocxDecoder, DocxProbe, OdsDecoder, OdsEncoder, OdsProbe, OdtDecoder, OdtEncoder, OdtProbe,
    XlsxProbe,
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

/// `odt-merged-libreoffice.odt` is an HTML table with `colspan` and
/// `rowspan`, saved as ODT by LibreOffice Writer 24.2.
#[test]
fn merged_cells_keep_the_columns() {
    let input = include_bytes!("fixtures/odt-merged-libreoffice.odt");
    let blocks = document(&OdtDecoder, input).blocks;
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
    assert_eq!(table, Some(&Block::Table(expected)));
}

#[test]
fn a_pandoc_text_document_reads_as_its_docx_does() {
    let odt = document(&OdtDecoder, ODT_PANDOC).blocks;
    let docx = document(&DocxDecoder, include_bytes!("fixtures/docx-pandoc.docx")).blocks;
    // pandoc's ODT table heading style is bold, its DOCX one is not: the
    // header row's look, not strong text.
    assert_eq!(odt, docx);
}

fn odt(blocks: Vec<Block>) -> Result<Vec<u8>, Error> {
    OdtEncoder.encode(
        &Object::Document(Document { blocks }),
        &EncodeOptions::default(),
    )
}

#[test]
fn text_documents_round_trip() {
    for fixture in [ODT_PANDOC, ODT_LIBREOFFICE] {
        let original = document(&OdtDecoder, fixture);
        let bytes = odt(original.blocks.clone()).unwrap();
        assert_eq!(OdtProbe.probe(&bytes), Confidence::Certain);
        assert_eq!(document(&OdtDecoder, &bytes), original);
        // The same document gives the same bytes.
        assert_eq!(odt(original.blocks).unwrap(), bytes);
    }
    let text = |t: &str| Inline::Text(t.to_owned());
    let item = |t: &str| vec![Block::Paragraph(vec![text(t)])];
    // Spaces ODF collapses, tabs, breaks, code that keeps its indent,
    // formatting inside links, lists restarting, an empty item, a table
    // whose rows differ in length.
    let original = vec![
        Block::Paragraph(vec![
            text("two  spaces\tand a tab "),
            Inline::Strong(vec![Inline::Emphasis(vec![text("both")])]),
            Inline::HardBreak,
            text("  after"),
            Inline::Code("a  b".into()),
        ]),
        Block::Code {
            info: String::new(),
            text: "fn main() {\n    let x = 1;\n\n}".into(),
        },
        Block::Paragraph(vec![Inline::Link {
            url: "https://a.example/?a=1&b=2".into(),
            title: "A title".into(),
            content: vec![text("a "), Inline::Strong(vec![text("link")])],
        }]),
        Block::List {
            start: Some(7),
            tight: true,
            items: vec![
                item("seven"),
                vec![
                    Block::Paragraph(vec![text("eight")]),
                    Block::List {
                        start: None,
                        tight: true,
                        items: vec![item("bullet"), vec![]],
                    },
                ],
            ],
        },
        Block::List {
            start: Some(1),
            tight: true,
            items: vec![item("one again")],
        },
        Block::Quote(vec![Block::Paragraph(vec![text("quoted")])]),
        Block::ThematicBreak,
        Block::Table(Table::new(
            true,
            vec![
                vec![vec![text("a")], vec![Inline::Strong(vec![text("b")])]],
                vec![vec![text("1"), Inline::HardBreak, text("2")]],
            ],
        )),
        Block::Heading {
            level: 2,
            content: vec![text("End")],
        },
    ];
    let back = document(&OdtDecoder, &odt(original.clone()).unwrap()).blocks;
    assert_eq!(back, original);
    assert_eq!(document(&OdtDecoder, &odt(Vec::new()).unwrap()).blocks, []);
}

#[test]
fn a_table_in_a_list_item_is_lifted_out() {
    // ODF has no table inside a list item (LibreOffice drops one): the
    // lists close around it and the numbering goes on after it.
    let text = |t: &str| Inline::Text(t.to_owned());
    let table = Block::Table(Table::new(
        false,
        vec![vec![vec![text("t1")], vec![text("t2")]]],
    ));
    let list = |start: u64, items: Vec<Vec<Block>>| Block::List {
        start: Some(start),
        tight: true,
        items,
    };
    let bytes = odt(vec![list(
        4,
        vec![
            vec![Block::Paragraph(vec![text("item")]), table.clone()],
            vec![Block::Paragraph(vec![text("depois")])],
        ],
    )])
    .unwrap();
    assert_eq!(
        document(&OdtDecoder, &bytes).blocks,
        [
            list(4, vec![vec![Block::Paragraph(vec![text("item")])]]),
            table,
            list(5, vec![vec![Block::Paragraph(vec![text("depois")])]]),
        ]
    );
}

#[test]
fn text_document_refusals() {
    let bell = vec![Block::Paragraph(vec![Inline::Text("ding\u{7}".into())])];
    assert!(matches!(odt(bell), Err(Error::WouldLoseData(_))));
    let mut deep = Block::Paragraph(vec![Inline::Text("deep".into())]);
    for _ in 0..11 {
        deep = Block::List {
            start: None,
            tight: true,
            items: vec![vec![deep]],
        };
    }
    assert!(matches!(odt(vec![deep]), Err(Error::WouldLoseData(_))));
}

#[test]
fn tables_round_trip_with_merged_cells_and_alignment() {
    let cell = |t: &str| match t {
        "" => Vec::new(),
        t => vec![Inline::Text(t.to_owned())],
    };
    let mut table = Table::new(
        true,
        [
            &["a", "", "b"][..],
            &["c", "d", "e"],
            &["", "f", ""],
            &["", "", ""],
            &["g", "h"],
        ]
        .map(|row| row.iter().map(|t| cell(t)).collect())
        .to_vec(),
    );
    table.align = vec![Some(Align::Left), Some(Align::Center), Some(Align::Right)];
    table.spans = [[0, 0, 1, 2], [1, 0, 3, 1], [2, 1, 2, 2]]
        .map(|[row, column, rows, columns]| Span {
            row,
            column,
            rows,
            columns,
        })
        .to_vec();
    let bytes = odt(vec![Block::Table(table.clone())]).unwrap();
    assert_eq!(document(&OdtDecoder, &bytes).blocks, [Block::Table(table)]);
}

#[test]
fn libreoffice_keeps_what_our_docx_holds() {
    // Lists continued across a paragraph and restarted at 3, the rule as a
    // bordered paragraph, quotes and code by style.
    let mut expected = document(&OdtDecoder, ODT_PANDOC);
    // LibreOffice writes the DOCX table style's bold header as bold text.
    let Some(Block::Table(table)) = expected.blocks.get_mut(10) else {
        panic!("block 10 is the table");
    };
    table.align = vec![Some(Align::Left); 2];
    for cell in &mut table.rows[0] {
        *cell = vec![Inline::Strong(std::mem::take(cell))];
    }
    assert_eq!(document(&OdtDecoder, ODT_LIBREOFFICE), expected);
}

/// Made with LibreOffice in Brazilian Portuguese, so its quote and code
/// styles are `Bloco de citação` and `Texto préformatado`; inline code keeps
/// pandoc's `Source_Text`. It says that each paragraph is on the left.
#[test]
fn a_libreoffice_docx_keeps_quotes_and_code() {
    let docx = include_bytes!("fixtures/docx-libreoffice.docx");
    let docx = document(&DocxDecoder, docx).blocks;
    let mut odt = document(&OdtDecoder, ODT_PANDOC).blocks;
    if let Some(Block::Table(table)) = odt.get_mut(10) {
        table.align = vec![Some(Align::Left); 2];
    }
    assert_eq!(docx.len(), odt.len());
    for (i, (docx, odt)) in docx.iter().zip(&odt).enumerate() {
        // LibreOffice gives each sub-item a numbering that overrides level 0
        // only, so Word numbers them.
        if i != 3 {
            assert_eq!(docx, odt, "block {i}");
        }
    }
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
fn column_names_repeated_per_row_are_bounded() {
    let limits = Limits {
        max_input_bytes: 1 << 20,
        ..Limits::default()
    };
    let rows = vec![row(&[(&"k".repeat(1000), Value::Int(1))]); 1200];
    let ods = ods(Value::Array(rows)).unwrap();
    assert!(matches!(
        OdsDecoder.decode(&ods, &DecodeContext::new(&limits)),
        Err(Error::LimitExceeded("office: repeated column names"))
    ));
    decode(&OdsDecoder, &ods);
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
