//! `ipynb-features.ipynb` has every kind of cell and output, laid out as
//! Jupyter saves a notebook. pandoc 3.4 reads the same words from it.

use primateria_core::{
    Block, Confidence, DecodeContext, Decoder, Error, Inline, Limits, Object, Probe, Result, Table,
};
use primateria_format_jupyter::{IpynbDecoder, IpynbProbe};

const FEATURES: &[u8] = include_bytes!("fixtures/ipynb-features.ipynb");
const DOT: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn decode(input: &[u8]) -> Result<Vec<Block>> {
    match IpynbDecoder.decode(input, &DecodeContext::new(&Limits::default()))? {
        Object::Document(document) => Ok(document.blocks),
        other => panic!("{other:?}"),
    }
}

fn text(text: &str) -> Vec<Inline> {
    vec![Inline::Text(text.into())]
}

fn code(info: &str, text: &str) -> Block {
    Block::Code {
        info: info.into(),
        text: text.into(),
    }
}

fn picture(alt: &str) -> Block {
    Block::Paragraph(vec![Inline::Image {
        url: DOT.into(),
        title: String::new(),
        alt: text(alt),
        width: None,
        height: None,
    }])
}

#[test]
fn every_kind_of_cell_and_output() {
    assert_eq!(IpynbProbe.probe(FEATURES), Confidence::Certain);
    let blocks = decode(FEATURES).unwrap();
    assert!(matches!(&blocks[0], Block::Heading { level: 1, .. }));
    assert!(matches!(&blocks[1], Block::Paragraph(_)));
    assert!(matches!(&blocks[2], Block::List { items, .. } if items.len() == 2));
    assert_eq!(
        blocks[3..],
        [
            picture("um ponto"),
            code("python", "print(\"olá\\nmundo\")\n42\n"),
            code("", "olá\nmundo\n"),
            code("", "42\n"),
            code("python", "df\n"),
            Block::Table(Table::new(
                true,
                vec![vec![vec![], text("loja")], vec![text("0"), text("Centro")]]
            )),
            picture("<Figure size 640x480 with 1 Axes>"),
            code("python", "1/0\n"),
            code(
                "",
                &format!(
                    "{}\nZeroDivisionError                         \
                     Traceback (most recent call last)\n\
                     ZeroDivisionError: division by zero\n",
                    "-".repeat(75)
                )
            ),
            code("", "\\newpage\n"),
        ]
    );
}

#[test]
fn covered_cells_count_over_all_the_outputs() {
    let limits = Limits {
        max_data_nodes: 100,
        ..Limits::default()
    };
    // The output of each cell has 59 covered cells.
    let cell = "{\"cell_type\": \"code\", \"source\": [], \"outputs\": [{\"output_type\": \
        \"display_data\", \"data\": {\"text/html\": \"<table><tr><td colspan=60>a<td>b</table>\"}}]}";
    let read = |cells: usize| {
        let cells = vec![cell; cells].join(",");
        let notebook = format!("{{\"nbformat\": 4, \"cells\": [{cells}]}}");
        IpynbDecoder
            .decode(notebook.as_bytes(), &DecodeContext::new(&limits))
            .map(|_| ())
    };
    assert!(read(1).is_ok());
    assert!(matches!(read(2), Err(Error::LimitExceeded("data nodes"))));
}

#[test]
fn refusals() {
    for (input, unsupported) in [
        ("{\"nbformat\": 3, \"worksheets\": [], \"cells\": []}", true),
        ("{\"cells\": []}", false),
        ("{\"nbformat\": 4}", false),
        ("[]", false),
        ("", false),
        (
            "{\"nbformat\": 4, \"cells\": [{\"cell_type\": \"x\", \"source\": \"\"}]}",
            false,
        ),
        (
            "{\"nbformat\": 4, \"cells\": [{\"cell_type\": \"code\"}]}",
            false,
        ),
        (
            "{\"nbformat\": 4, \"cells\": [{\"cell_type\": \"code\", \"source\": [], \"outputs\": \
             [{\"output_type\": \"display_data\", \"data\": {\"application/x\": {}}}]}]}",
            true,
        ),
    ] {
        match decode(input.as_bytes()) {
            Err(Error::UnsupportedFeature(_)) => assert!(unsupported, "{input}"),
            Err(Error::Corrupt(_)) => assert!(!unsupported, "{input}"),
            other => panic!("{input}: {other:?}"),
        }
    }
    let empty = decode(b"{\"nbformat\": 4, \"cells\": []}").unwrap();
    assert!(empty.is_empty());
}
