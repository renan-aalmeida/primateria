//! `epub-pandoc.epub` is pandoc 3.4's EPUB 3 of the Markdown behind
//! `docx-pandoc.docx`, with the title "Relatório".

use primateria_core::{
    Block, Confidence, DecodeContext, Decoder, Document, EncodeOptions, Encoder, Error, Inline,
    Limits, Object, Probe, Table,
};
use primateria_format_office::{
    DocxDecoder, DocxProbe, EpubDecoder, EpubEncoder, EpubProbe, OdtProbe, XlsxProbe,
};

const EPUB: &[u8] = include_bytes!("fixtures/epub-pandoc.epub");

fn blocks(decoder: &dyn Decoder, input: &[u8]) -> Vec<Block> {
    match decoder.decode(input, &DecodeContext::new(&Limits::default())) {
        Ok(Object::Document(document)) => document.blocks,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_pandoc_book_reads_as_its_docx_after_the_title_page() {
    let book = blocks(&EpubDecoder, EPUB);
    let docx = blocks(&DocxDecoder, include_bytes!("fixtures/docx-pandoc.docx"));
    assert_eq!(
        book[0],
        Block::Heading {
            level: 1,
            content: vec![Inline::Text("Relatório".into())]
        }
    );
    assert_eq!(book.len(), docx.len() + 1);
    for (i, (book, docx)) in book[1..].iter().zip(&docx).enumerate() {
        // HTML (as Markdown) keeps a code block's last newline; DOCX has none.
        let book = match book {
            Block::Code { info, text } => Block::Code {
                info: info.clone(),
                text: text.trim_end_matches('\n').to_owned(),
            },
            other => other.clone(),
        };
        assert_eq!(&book, docx, "block {i}");
    }
}

#[test]
fn only_epub_packages_probe_as_epub() {
    assert_eq!(EpubProbe.probe(EPUB), Confidence::Certain);
    assert_eq!(OdtProbe.probe(EPUB), Confidence::No);
    assert_eq!(DocxProbe.probe(EPUB), Confidence::No);
    assert_eq!(XlsxProbe.probe(EPUB), Confidence::No);
    let odt = include_bytes!("fixtures/odt-pandoc.odt");
    assert_eq!(EpubProbe.probe(odt), Confidence::No);
    assert_eq!(EpubProbe.probe(b"PK\x03\x04"), Confidence::No);
}

fn encode(blocks: Vec<Block>) -> Result<Vec<u8>, Error> {
    EpubEncoder.encode(
        &Object::Document(Document { blocks }),
        &EncodeOptions::default(),
    )
}

fn text(t: &str) -> Inline {
    Inline::Text(t.to_owned())
}

fn heading(level: u8, t: &str) -> Block {
    Block::Heading {
        level,
        content: vec![text(t)],
    }
}

#[test]
fn books_round_trip_byte_for_byte_the_same() {
    let original = blocks(&EpubDecoder, EPUB);
    let book = encode(original.clone()).unwrap();
    assert_eq!(EpubProbe.probe(&book), Confidence::Certain);
    // `mimetype` first and stored, as readers check before unzipping.
    assert_eq!(&book[30..38], b"mimetype");
    assert_eq!(&book[38..58], b"application/epub+zip");
    assert_eq!(blocks(&EpubDecoder, &book), original);
    assert_eq!(encode(original).unwrap(), book);
}

#[test]
fn a_chapter_per_top_heading_and_images_as_links() {
    let original = vec![
        Block::Paragraph(vec![text("Preface")]),
        heading(1, "One"),
        heading(2, "One.1"),
        heading(1, "Two"),
        Block::Paragraph(vec![
            Inline::Image {
                url: "cover.png".into(),
                title: String::new(),
                alt: vec![text("Cover")],
                width: None,
                height: None,
            },
            Inline::Link {
                url: "https://a.example/".into(),
                title: String::new(),
                content: vec![Inline::Image {
                    url: "i.png".into(),
                    title: String::new(),
                    alt: vec![text("icon")],
                    width: None,
                    height: None,
                }],
            },
        ]),
        Block::Table(Table::new(
            true,
            vec![
                vec![vec![text("Foto")]],
                vec![vec![Inline::Image {
                    url: "cell.png".into(),
                    title: String::new(),
                    alt: vec![text("cell")],
                    width: None,
                    height: None,
                }]],
            ],
        )),
    ];
    let book = encode(original.clone()).unwrap();
    let names = String::from_utf8_lossy(&book);
    assert!(names.contains("EPUB/text/ch003.xhtml") && !names.contains("EPUB/text/ch004.xhtml"));
    let mut expected = original;
    expected[4] = Block::Paragraph(vec![
        Inline::Link {
            url: "cover.png".into(),
            title: String::new(),
            content: vec![text("Cover")],
        },
        Inline::Link {
            url: "https://a.example/".into(),
            title: String::new(),
            content: vec![text("icon")],
        },
    ]);
    expected[5] = Block::Table(Table::new(
        true,
        vec![
            vec![vec![text("Foto")]],
            vec![vec![Inline::Link {
                url: "cell.png".into(),
                title: String::new(),
                content: vec![text("cell")],
            }]],
        ],
    ));
    assert_eq!(blocks(&EpubDecoder, &book), expected);
    // An empty document is a book with one empty chapter.
    assert_eq!(blocks(&EpubDecoder, &encode(Vec::new()).unwrap()), []);
}

#[test]
fn control_characters_are_refused() {
    let bell = vec![Block::Paragraph(vec![text("ding\u{7}")])];
    assert!(matches!(encode(bell), Err(Error::WouldLoseData(_))));
}
