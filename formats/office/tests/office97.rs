//! RTF, and the binary formats of Office 97 to 2003, as LibreOffice 24.2 saves
//! them: `rtf-libreoffice.rtf` is its RTF of `docx-pandoc.docx`,
//! `doc-libreoffice.doc` its DOC of this crate's RTF of the same document, and
//! `xls-libreoffice.xls` its XLS of `xlsx-libreoffice.xlsx`. LibreOffice does not
//! mark the header row of a table in either document, and its RTF has a plain
//! rectangle for the thematic break. `rtf-merged-libreoffice.rtf` and
//! `doc-merged-libreoffice.doc` are an HTML table with `colspan`, `rowspan` and
//! `align`: a cell merged across columns is only a wider one in them.

use primateria_core::{
    Align, Block, Confidence, DecodeContext, Decoder, Document, EncodeOptions, Encoder, Error,
    Inline, Limits, Object, Probe, Result, Span, Table, Value,
};
use primateria_format_office::{
    DocDecoder, DocProbe, DocxDecoder, RtfDecoder, RtfEncoder, RtfProbe, XlsDecoder, XlsProbe,
    XlsxDecoder,
};

const DOCX: &[u8] = include_bytes!("fixtures/docx-pandoc.docx");
const DOC: &[u8] = include_bytes!("fixtures/doc-libreoffice.doc");
const RTF: &[u8] = include_bytes!("fixtures/rtf-libreoffice.rtf");
const XLS: &[u8] = include_bytes!("fixtures/xls-libreoffice.xls");

fn decode<'a>(decoder: &dyn Decoder, input: &'a [u8]) -> Result<Object<'a>> {
    decoder.decode(input, &DecodeContext::new(&Limits::default()))
}

fn blocks(decoder: &dyn Decoder, input: &[u8]) -> Vec<Block> {
    match decode(decoder, input).unwrap() {
        Object::Document(document) => document.blocks,
        other => panic!("{other:?}"),
    }
}

fn rtf(blocks: Vec<Block>) -> Result<Vec<u8>> {
    let document = Document { blocks };
    RtfEncoder.encode(&Object::Document(document), &EncodeOptions::default())
}

fn text(text: &str) -> Inline {
    Inline::Text(text.to_owned())
}

fn paragraph(content: &str) -> Block {
    Block::Paragraph(vec![text(content)])
}

/// The document with its table as LibreOffice saves it: an empty header row, and
/// the header among the others. `bold` is whether RTF's bold header went in.
fn without_header(mut blocks: Vec<Block>, bold: bool) -> Vec<Block> {
    for block in &mut blocks {
        if let Block::Table(Table { header, rows, .. }) = block {
            *header = false;
            for cell in rows[0].iter_mut().filter(|_| bold) {
                *cell = vec![Inline::Strong(std::mem::take(cell))];
            }
        }
    }
    blocks
}

#[test]
fn rtf_and_doc_read_as_the_docx_does() {
    let docx = blocks(&DocxDecoder, DOCX);
    let mut expected = without_header(docx.clone(), false);
    expected.retain(|block| *block != Block::ThematicBreak);
    for block in &mut expected {
        if let Block::Table(table) = block {
            table.align = vec![Some(Align::Left); 2];
        }
    }
    assert_eq!(blocks(&RtfDecoder, RTF), expected);
    assert_eq!(blocks(&DocDecoder, DOC), without_header(docx.clone(), true));
    let written = rtf(docx.clone()).unwrap();
    assert!(written.is_ascii());
    assert_eq!(blocks(&RtfDecoder, &written), docx);
}

/// The table with this text in its cells, and the row, column, rows and columns of
/// each merged one.
fn table(rows: &[&[&str]], spans: &[[usize; 4]]) -> Table {
    let cell = |content: &&str| match *content {
        "" => Vec::new(),
        content => vec![text(content)],
    };
    let row = |row: &&[&str]| row.iter().map(cell).collect();
    let mut table = Table::new(false, rows.iter().map(row).collect());
    let span = |&[row, column, rows, columns]: &[usize; 4]| Span {
        row,
        column,
        rows,
        columns,
    };
    table.spans = spans.iter().map(span).collect();
    table
}

#[test]
fn merged_cells_keep_the_columns() {
    let mut expected = table(
        &[
            &["Item", "Jan", "Fev", "Total"],
            &["A", "sem venda", "", "0"],
            &["B", "1", "2", "3"],
            &["", "4", "5", "9"],
            &["C", "bloco", "", "7"],
            &["D", "", "", "8"],
        ],
        &[[1, 1, 1, 2], [2, 0, 2, 1], [4, 1, 2, 2]],
    );
    expected.header = true;
    let doc = blocks(
        &DocDecoder,
        include_bytes!("fixtures/doc-merged-libreoffice.doc"),
    );
    assert_eq!(doc[0], Block::Table(expected.clone()));
    let rtf = blocks(
        &RtfDecoder,
        include_bytes!("fixtures/rtf-merged-libreoffice.rtf"),
    );
    // The header is not marked as one: its cells are bold, and in the middle.
    expected.header = false;
    for cell in &mut expected.rows[0] {
        *cell = vec![Inline::Strong(std::mem::take(cell))];
    }
    expected.align = vec![None, Some(Align::Center), Some(Align::Center)];
    assert_eq!(rtf[0], Block::Table(expected));
}

#[test]
fn rtf_tables_keep_merged_cells_and_alignment() {
    let read = |rows: &str| {
        let input = format!("{{\\rtf1 {rows}\\pard end\\par}}");
        let mut blocks = blocks(&RtfDecoder, input.as_bytes());
        assert_eq!(blocks.pop(), Some(paragraph("end")));
        match blocks.pop() {
            Some(Block::Table(table)) if blocks.is_empty() => table,
            other => panic!("{other:?}"),
        }
    };
    let row = |cells: [&str; 3]| {
        cells
            .map(|cell| format!("\\pard\\intbl {cell}\\cell"))
            .concat()
    };
    // As Word writes them: from the margin of the first cell, the covered cells too,
    // and what a row is like also after its cells.
    let three = r"\trowd\trleft-108\cellx892\cellx1892\cellx2892 ";
    let both = r"\trowd\trleft-108\clmgf\clvmgf\cellx892\clmrg\clvmgf\cellx1892\cellx2892 ";
    let below = r"\trowd\trleft-108\clmgf\clvmrg\cellx892\clmrg\clvmrg\cellx1892\cellx2892 ";
    let rows = [
        three.to_owned() + &row(["a", "b", "c"]) + three + r"\row ",
        both.to_owned() + &row(["d", "", "e"]) + both + r"\row ",
        below.to_owned() + &row(["", "", "f"]) + below + r"\row ",
    ];
    let merged = table(
        &[&["a", "b", "c"], &["d", "", "e"], &["", "", "f"]],
        &[[1, 0, 2, 2]],
    );
    assert_eq!(read(&rows.concat()), merged);
    // What a row is like holds until another is; and one starts later.
    let rows = [
        r"\trowd\cellx1000\cellx2000\cellx3000",
        &row(["a", "b", "c"]),
        r"\row",
        &row(["d", "e", "f"]),
        r"\row\trowd\trleft1000\cellx3000\pard\intbl g\cell\row",
    ];
    assert_eq!(
        read(&rows.concat()),
        table(
            &[&["a", "b", "c"], &["d", "e", "f"], &["", "g", ""]],
            &[[2, 1, 1, 2]]
        )
    );
    // No edges at all.
    let rows = r"\trowd ".to_owned() + &row(["a", r"\qr b", r"\qc c"]) + r"\row";
    let mut plain = table(&[&["a", "b", "c"]], &[]);
    plain.align = vec![None, Some(Align::Right), Some(Align::Center)];
    assert_eq!(read(&rows), plain);

    let mut whole = table(
        &[&["a", "", "b"], &["c", "d", "e"], &["", "f", "g"]],
        &[[0, 0, 1, 2], [1, 0, 2, 1]],
    );
    whole.header = true;
    whole.align = vec![Some(Align::Left), Some(Align::Center), Some(Align::Right)];
    let whole = vec![Block::Table(whole)];
    assert_eq!(blocks(&RtfDecoder, &rtf(whole.clone()).unwrap()), whole);
}

#[test]
fn xls_reads_as_the_xlsx_does() {
    let xlsx = include_bytes!("fixtures/xlsx-libreoffice.xlsx");
    let (Object::Data(xls), Object::Data(xlsx)) = (
        decode(&XlsDecoder, XLS).unwrap(),
        decode(&XlsxDecoder, xlsx).unwrap(),
    ) else {
        panic!()
    };
    assert_eq!(xls, xlsx);
}

/// A workbook of one sheet: `name` in its first row, and in each of the `rows`
/// below the number 1, or `shared` as a shared string. No encoder writes XLS.
fn xls_column(name: &str, shared: Option<&str>, rows: u16) -> Vec<u8> {
    let record = |kind: u16, data: &[u8]| {
        let len = data.len() as u16;
        [&kind.to_le_bytes(), &len.to_le_bytes(), data].concat()
    };
    let (start, end) = (record(0x0809, &[0, 6]), record(0x000A, &[]));
    let text = |head: &[u8], text: &str| {
        let len = (text.len() as u16).to_le_bytes();
        [head, &len, &[0], text.as_bytes()].concat()
    };
    let strings = shared.map_or(Vec::new(), |shared| {
        record(0x00FC, &text(&[1, 0, 0, 0, 1, 0, 0, 0], shared))
    });
    // The sheet "S", after the 23 bytes of the other records and the strings.
    let [low, high] = (23 + strings.len() as u16).to_le_bytes();
    let sheet = record(0x0085, &[low, high, 0, 0, 0, 0, 1, 0, b'S']);
    let mut stream = [&start[..], &sheet, &strings, &end, &start].concat();
    stream.extend(record(0x0204, &text(&[0; 6], name)));
    for row in 1..=rows {
        let [low, high] = row.to_le_bytes();
        let (kind, value) = match shared {
            Some(_) => (0x00FD, 0),
            None => (0x027E, 1 << 2 | 2),
        };
        stream.extend(record(kind, &[low, high, 0, 0, 0, 0, value, 0, 0, 0]));
    }
    stream.extend(end);

    // The compound file: a header, then sector 0 with the sector after each,
    // sector 1 with the directory, and the stream from sector 2 on.
    let mut header = [0xFF; 512];
    header[..8].copy_from_slice(&XLS[..8]);
    header[30..32].copy_from_slice(&[9, 0]);
    header[48..52].copy_from_slice(&1u32.to_le_bytes());
    header[56..60].fill(0);
    header[76..80].fill(0);
    let last = stream.len().div_ceil(512) as u32 + 1;
    assert!(last < 128, "one sector of the table is enough");
    let next = |n| {
        if (2..last).contains(&n) {
            n + 1
        } else {
            u32::MAX
        }
    };
    let table = (0..128).flat_map(|n| next(n).to_le_bytes());
    let mut directory = [0; 512];
    directory[76..80].copy_from_slice(&1u32.to_le_bytes());
    directory[116..120].fill(0xFF);
    let entry = &mut directory[128..256];
    for (unit, letter) in entry.chunks_exact_mut(2).zip(b"Workbook") {
        unit[0] = *letter;
    }
    entry[66] = 2;
    entry[68..76].fill(0xFF);
    entry[116..120].copy_from_slice(&2u32.to_le_bytes());
    entry[120..124].copy_from_slice(&(stream.len() as u32).to_le_bytes());
    let mut file = header.to_vec();
    file.extend(table);
    file.extend(directory);
    file.extend(stream);
    file
}

#[test]
fn xls_column_names_repeated_per_row_are_bounded() {
    let limits = Limits {
        max_input_bytes: 1 << 20,
        ..Limits::default()
    };
    let xls = xls_column(&"k".repeat(1000), None, 1200);
    assert!(matches!(
        XlsDecoder.decode(&xls, &DecodeContext::new(&limits)),
        Err(Error::LimitExceeded("office: repeated column names"))
    ));
    let Ok(Object::Data(Value::Array(rows))) = decode(&XlsDecoder, &xls) else {
        panic!()
    };
    assert_eq!(rows.len(), 1200);
}

#[test]
fn an_xls_shared_text_used_by_many_cells_is_bounded() {
    let limits = Limits {
        max_input_bytes: 1 << 20,
        ..Limits::default()
    };
    let text = "v".repeat(1000);
    let xls = xls_column("k", Some(&text), 1200);
    assert!(matches!(
        XlsDecoder.decode(&xls, &DecodeContext::new(&limits)),
        Err(Error::LimitExceeded("office: cell text"))
    ));
    let Ok(Object::Data(Value::Array(rows))) = decode(&XlsDecoder, &xls) else {
        panic!()
    };
    let row = Value::Map(vec![("k".into(), Value::String(text.into()))]);
    assert_eq!(rows, vec![row; 1200]);
}

#[test]
fn rtf_as_wordpad_writes_it() {
    let input = br"{\rtf1\ansi\ansicpg1252\deff0\nouicompat{\fonttbl{\f0\fnil\fcharset0 Calibri;}{\f1\fnil\fcharset204 Calibri;}{\f2\fnil\fcharset2 Symbol;}}
{\*\generator Riched20 10.0.19041}\viewkind4\uc1
\pard\sa200\sl276\slmult1\f0\fs22\lang22 A\'e7\'e3o \b forte\b0 , \f1\'cf\'f0\f0  \u-10179?\u-8704?\par

\pard{\pntext\f2\'B7\tab}{\*\pn\pnlvlblt\pnf2\pnindent0{\pntxtb\'B7}}\fi-360\li720 um\par
{\pntext\f2\'B7\tab}dois\line tr\'eas\par
\pard x{\v oculto}{\*\nada de fora}{\pict\wmetafile8 0102}\{y\}\~z\par
}
";
    assert_eq!(RtfProbe.probe(input), Confidence::Certain);
    assert_eq!(
        blocks(&RtfDecoder, input),
        [
            Block::Paragraph(vec![
                text("Ação "),
                Inline::Strong(vec![text("forte")]),
                text(", Пр \u{1F600}"),
            ]),
            Block::List {
                start: None,
                tight: true,
                items: vec![
                    vec![paragraph("um")],
                    vec![Block::Paragraph(vec![
                        text("dois"),
                        Inline::HardBreak,
                        text("três")
                    ])],
                ],
            },
            paragraph("x{y}\u{A0}z"),
        ]
    );
}

#[test]
fn rtf_keeps_what_it_can_and_refuses_the_rest() {
    let list = |start, items: Vec<Vec<Block>>| Block::List {
        start,
        tight: true,
        items,
    };
    let kept = vec![
        paragraph("a\\b {c} \u{1F600} é"),
        list(
            Some(3),
            vec![
                vec![paragraph("três"), list(None, vec![vec![paragraph("sub")]])],
                vec![paragraph("quatro")],
            ],
        ),
        Block::ThematicBreak,
        list(Some(1), vec![vec![paragraph("outra")]]),
        Block::Code {
            info: String::new(),
            text: "if x {\n\ty();\n}".into(),
        },
        Block::Quote(vec![paragraph("citação")]),
        Block::Table(Table::new(
            true,
            vec![vec![vec![text("a")], vec![]], vec![vec![], vec![text("b")]]],
        )),
    ];
    let written = rtf(kept.clone()).unwrap();
    assert_eq!(blocks(&RtfDecoder, &written), kept);
    assert_eq!(rtf(kept).unwrap(), written);

    let lose = |blocks| matches!(rtf(blocks), Err(Error::WouldLoseData(_)));
    assert!(lose(vec![paragraph("bell\u{7}")]));
    let nested = |depth| (0..depth).fold(paragraph("x"), |inner, _| list(None, vec![vec![inner]]));
    assert!(!lose(vec![nested(9)]));
    assert!(lose(vec![nested(10)]));
}

#[test]
fn refusals_and_probes() {
    for (probe, input) in [
        (&DocProbe as &dyn Probe, DOC),
        (&RtfProbe, RTF),
        (&XlsProbe, XLS),
    ] {
        assert_eq!(probe.probe(input), Confidence::Certain);
        assert_eq!(probe.probe(DOCX), Confidence::No);
        assert_eq!(probe.probe(&input[..4]), Confidence::No);
    }
    assert_eq!(DocProbe.probe(XLS), Confidence::No);
    assert_eq!(XlsProbe.probe(DOC), Confidence::No);

    let unsupported = |decoder: &dyn Decoder, input: &[u8]| match decode(decoder, input) {
        Err(Error::UnsupportedFeature(why)) => why.to_owned(),
        other => panic!("{other:?}"),
    };
    // The bits of the Word document's header that say it is encrypted, and the
    // version of Word 95.
    let fib = |at: usize, value: u8| {
        let mut input = DOC.to_vec();
        let start = input.windows(4).position(|w| w == [0xEC, 0xA5, 1, 1]);
        input[start.unwrap() + at] = value;
        input
    };
    assert!(unsupported(&DocDecoder, &fib(11, 0x13)).contains("encrypted"));
    assert!(unsupported(&DocDecoder, &fib(3, 0)).contains("Word"));
    let japanese = br"{\rtf1\ansi\ansicpg932 \'82\'a0}";
    assert!(unsupported(&RtfDecoder, japanese).contains("code page"));
    assert!(matches!(
        decode(&RtfDecoder, br"{\rtf1 {a}"),
        Err(Error::Corrupt(_))
    ));
}

/// Damage gives an error or a document, never a panic or an endless loop.
#[test]
fn damaged_files_do_not_panic() {
    for (decoder, input) in [
        (&DocDecoder as &dyn Decoder, DOC),
        (&RtfDecoder, RTF),
        (&XlsDecoder, XLS),
    ] {
        for at in (0..input.len()).step_by(97) {
            let _ = decode(decoder, &input[..at]);
            for value in [0, 1, 0x7F, 0xFF] {
                let mut damaged = input.to_vec();
                damaged[at] = value;
                let _ = decode(decoder, &damaged);
            }
        }
    }
}
