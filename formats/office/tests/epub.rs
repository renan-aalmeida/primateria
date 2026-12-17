//! `epub-pandoc.epub` is pandoc 3.4's EPUB 3 of the Markdown behind
//! `docx-pandoc.docx`, with the title "Relatório".

use primateria_core::{Block, Confidence, DecodeContext, Decoder, Inline, Limits, Object, Probe};
use primateria_format_office::{
    DocxDecoder, DocxProbe, EpubDecoder, EpubProbe, OdtProbe, XlsxProbe,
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
