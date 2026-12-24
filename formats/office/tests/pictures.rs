//! Pictures in documents. `*-pictures-pandoc.*` are pandoc 3.2.1's of a page with
//! a PNG and a JPEG picture, `*-pictures-libreoffice.*` are LibreOffice's of those;
//! `docx-pictures.docx` has what Word writes (see `make_fixtures.py`).

use primateria_core::picture::{each_image, from_url, kind, size, to_url};
use primateria_core::{
    Block, DecodeContext, Decoder, Document, EncodeOptions, Encoder, Error, Inline, Limits, Object,
    Table,
};
use primateria_format_office::{
    DocxDecoder, DocxEncoder, EpubDecoder, EpubEncoder, OdpDecoder, OdtDecoder, OdtEncoder,
    PptxDecoder, RtfDecoder, RtfEncoder,
};

fn blocks(decoder: &dyn Decoder, input: &[u8], limits: &Limits) -> Result<Vec<Block>, Error> {
    match decoder.decode(input, &DecodeContext::new(limits))? {
        Object::Document(document) => Ok(document.blocks),
        other => panic!("{other:?}"),
    }
}

fn read(decoder: &dyn Decoder, input: &[u8]) -> Vec<Block> {
    blocks(decoder, input, &Limits::default()).unwrap()
}

fn write(encoder: &dyn Encoder, blocks: Vec<Block>) -> Vec<u8> {
    let document = Object::Document(Document { blocks });
    encoder
        .encode(&document, &EncodeOptions::default())
        .unwrap()
}

fn text(text: &str) -> Inline {
    Inline::Text(text.to_owned())
}

fn image(url: &str, alt: &str) -> Inline {
    Inline::Image {
        url: url.to_owned(),
        title: String::new(),
        alt: if alt.is_empty() {
            vec![]
        } else {
            vec![text(alt)]
        },
        width: None,
        height: None,
    }
}

fn link(content: Vec<Inline>) -> Inline {
    Inline::Link {
        url: "https://example.com/".to_owned(),
        title: String::new(),
        content,
    }
}

/// A PNG file as far as its header, which is all that these formats look at.
fn png(width: u32, height: u32) -> String {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    to_url(&bytes).unwrap()
}

/// The width and height that a document says a picture has.
type Said = (Option<u32>, Option<u32>);

/// `blocks` with every picture said to have this size.
fn sized(mut blocks: Vec<Block>, said: Said) -> Vec<Block> {
    each_image(&mut blocks, &mut |image| {
        if let Inline::Image { width, height, .. } = image {
            (*width, *height) = said;
        }
        Ok(())
    })
    .unwrap();
    blocks
}

/// Each picture's place among the blocks, kind, the size that its document says, and
/// description.
fn shown(blocks: &[Block]) -> Vec<(usize, &'static str, Said, String)> {
    let mut out = Vec::new();
    for (at, block) in blocks.iter().enumerate() {
        let Block::Paragraph(content) = block else {
            continue;
        };
        for inline in content {
            let inline = match inline {
                Inline::Link { url, content, .. } => {
                    assert_eq!(url, "https://example.com/");
                    &content[0]
                }
                inline => inline,
            };
            if let Inline::Image {
                url,
                alt,
                width,
                height,
                ..
            } = inline
            {
                let bytes = from_url(url).unwrap();
                let alt = match alt.as_slice() {
                    [Inline::Text(alt)] => alt.clone(),
                    alt => format!("{alt:?}"),
                };
                assert!(size(&bytes).is_some());
                out.push((at, kind(&bytes).unwrap(), (*width, *height), alt));
            }
        }
    }
    out
}

#[test]
fn text_documents_of_other_programs() {
    let expected = [
        (1, "png", (Some(32), Some(21)), "Red & blue: “é”".to_owned()),
        (2, "jpeg", (Some(21), Some(21)), "green".to_owned()),
        (3, "png", (Some(32), Some(21)), "linked".to_owned()),
    ];
    let docx = include_bytes!("fixtures/docx-pictures-libreoffice.docx");
    assert_eq!(shown(&read(&DocxDecoder, docx)), expected);
    let odt = include_bytes!("fixtures/odt-pictures-libreoffice.odt");
    assert_eq!(shown(&read(&OdtDecoder, odt)), expected);
}

#[test]
fn slides_of_other_programs() {
    let expected = [
        (1, "png", (Some(453), Some(303)), "red.png".to_owned()),
        (5, "jpeg", (Some(407), Some(407)), "green.jpeg".to_owned()),
    ];
    let pptx = include_bytes!("fixtures/pptx-pictures-pandoc.pptx");
    let odp = include_bytes!("fixtures/odp-pictures-libreoffice.odp");
    let (pptx, odp) = (read(&PptxDecoder, pptx), read(&OdpDecoder, odp));
    assert_eq!(shown(&pptx), expected, "{pptx:?}");
    assert_eq!(shown(&odp), expected, "{odp:?}");
}

#[test]
fn a_word_document() {
    let docx = include_bytes!("fixtures/docx-pictures.docx");
    let read = read(&DocxDecoder, docx);
    let Block::Paragraph(first) = &read[0] else {
        panic!("{read:?}");
    };
    let Inline::Image { url: red, .. } = &first[1] else {
        panic!("{read:?}");
    };
    assert_eq!(size(&from_url(red).unwrap()), Some((2, 1)));
    let mut tip = link(vec![image(red, "linked")]);
    if let Inline::Link { title, .. } = &mut tip {
        *title = "tip".to_owned();
    }
    let paragraphs = [
        vec![
            text("Before "),
            image(red, "Red & \"blue\""),
            text(" after"),
        ],
        vec![tip],
        vec![link(vec![image(red, "")])],
        vec![image(red, "once")],
        vec![image(red, "old")],
        vec![image("https://example.com/red.png", "elsewhere")],
        vec![text("Missing: nothing")],
    ];
    let paragraphs = paragraphs.map(Block::Paragraph).to_vec();
    assert_eq!(read, sized(paragraphs, (Some(2), Some(1))));
}

/// Pictures wherever inlines go.
fn everywhere() -> Vec<Block> {
    let (small, large) = (png(20, 10), png(4000, 3000));
    vec![
        Block::Heading {
            level: 1,
            content: vec![image(&small, "logo"), text(" Title")],
        },
        Block::Paragraph(vec![
            text("In "),
            image(&small, "a <line> & \"more\""),
            image(&small, ""),
            text(" twice"),
        ]),
        Block::Paragraph(vec![link(vec![image(&small, "linked")])]),
        Block::List {
            start: None,
            tight: true,
            items: vec![vec![Block::Paragraph(vec![image(&large, "in a list")])]],
        },
        Block::Quote(vec![Block::Paragraph(vec![image(&large, "in a quote")])]),
        Block::Table(Table::new(
            true,
            vec![
                vec![vec![text("a")], vec![text("b")]],
                vec![vec![image(&large, "in a cell")], vec![text("c")]],
            ],
        )),
    ]
}

#[test]
fn pictures_come_back_as_they_were() {
    let formats: [(&dyn Encoder, &dyn Decoder); 3] = [
        (&DocxEncoder, &DocxDecoder),
        (&OdtEncoder, &OdtDecoder),
        (&EpubEncoder, &EpubDecoder),
    ];
    // Not in its proportions.
    let document = sized(everywhere(), (Some(120), Some(45)));
    for (encoder, decoder) in formats {
        let back = read(decoder, &write(encoder, document.clone()));
        assert_eq!(back, document);
    }
}

#[test]
fn the_size_a_document_says_still_fits_its_place() {
    let one = |said| {
        let paragraph = Block::Paragraph(vec![text("a "), image(&png(20, 10), "b")]);
        sized(vec![paragraph], said)
    };
    let cases = [
        ((Some(192), None), "2.0000in", "1.0000in"),
        ((None, Some(192)), "4.0000in", "2.0000in"),
        ((Some(1300), Some(200)), "6.5000in", "1.0000in"),
    ];
    for (said, width, height) in cases {
        let (content, _) = part(&write(&OdtEncoder, one(said)), "content.xml");
        let expected = format!("svg:width=\"{width}\" svg:height=\"{height}\"");
        assert!(content.contains(&expected), "{expected}");
    }
    let rtf = String::from_utf8(write(&RtfEncoder, one((Some(100), None)))).unwrap();
    assert!(rtf.contains("\\picw20\\pich10\\picwgoal1500\\pichgoal750"));
    let (page, _) = part(
        &write(&EpubEncoder, one((Some(100), None))),
        "EPUB/text/ch001.xhtml",
    );
    assert!(page.contains(" alt=\"b\" width=\"100\" />"), "{page}");
}

/// The part `name` of a package, and the names of all.
fn part(package: &[u8], name: &str) -> (String, Vec<String>) {
    let (mut text, mut names) = (String::new(), Vec::new());
    let field = |at: usize, len: usize| {
        let bytes = &package[at..at + len];
        bytes.iter().rev().fold(0, |n, &b| n << 8 | usize::from(b))
    };
    let mut at = 0;
    while package[at..].starts_with(b"PK\x03\x04") {
        let (method, packed, named) = (field(at + 8, 2), field(at + 18, 4), field(at + 26, 2));
        let start = at + 30 + named;
        let this = String::from_utf8(package[at + 30..start].to_vec()).unwrap();
        at = start + packed;
        if this == name {
            assert_eq!(method, 8);
            let bytes = miniz_oxide::inflate::decompress_to_vec(&package[start..at]).unwrap();
            text = String::from_utf8(bytes).unwrap();
        }
        names.push(this);
    }
    (text, names)
}

#[test]
fn a_picture_is_kept_once_and_fits_its_place() {
    let docx = write(&DocxEncoder, everywhere());
    let (document, names) = part(&docx, "word/document.xml");
    let media: Vec<_> = names.iter().filter(|n| n.contains("media")).collect();
    assert_eq!(media, ["word/media/image1.png", "word/media/image2.png"]);
    let widths: Vec<f64> = document
        .split("<wp:extent cx=\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap().parse::<f64>().unwrap() / 914_400.0)
        .collect();
    let expected = [20.0 / 96.0; 4].into_iter().chain([6.0, 5.5, 3.1]);
    for (width, expected) in widths.iter().zip(expected) {
        assert!((width - expected).abs() < 0.001, "{widths:?}");
    }
    assert_eq!(widths.len(), 7);
    let (types, _) = part(&docx, "[Content_Types].xml");
    assert_eq!(types.matches("Extension=\"png\"").count(), 1);

    let (content, names) = part(&write(&OdtEncoder, everywhere()), "content.xml");
    assert_eq!(names.iter().filter(|n| n.contains("Pictures")).count(), 2);
    assert!(content.contains("svg:width=\"6.0000in\" svg:height=\"4.5000in\""));
    assert!(content.contains("svg:width=\"3.2500in\""));

    let rtf = String::from_utf8(write(&RtfEncoder, everywhere())).unwrap();
    let goals = ["300\\pichgoal150", "8640", "7920", "4464\\pichgoal3348"];
    for goal in goals {
        assert!(rtf.contains(&format!("\\picwgoal{goal}")), "{goal}");
    }
    assert!(rtf.contains(r#"{\sn wzDescription}{\sv a <line> & "more"}"#));
    // Its text is not taken for the document's.
    let back = format!("{:?}", read(&RtfDecoder, rtf.as_bytes()));
    assert!(back.contains("twice") && !back.contains("line"), "{back}");
}

#[test]
fn what_cannot_be_kept_is_its_description() {
    let damaged = "data:image/png;base64,!!!".to_owned();
    let unknown = "data:text/plain;base64,QUJD".to_owned();
    let webp = to_url(b"RIFF\0\0\0\0WEBPVP8 ").unwrap();
    for (encoder, decoder) in [
        (&DocxEncoder as &dyn Encoder, &DocxDecoder as &dyn Decoder),
        (&OdtEncoder, &OdtDecoder),
        (&RtfEncoder, &RtfDecoder),
    ] {
        for url in [&damaged, &unknown, &webp] {
            let page = vec![Block::Paragraph(vec![text("a "), image(url, "cat")])];
            let back = read(decoder, &write(encoder, page));
            assert_eq!(back, [Block::Paragraph(vec![text("a cat")])]);
        }
    }
}

#[test]
fn a_picture_shown_many_times_counts_each_time() {
    let mut bytes = from_url(&png(10, 10)).unwrap();
    bytes.resize(10_000, 0);
    let one = Block::Paragraph(vec![image(&to_url(&bytes).unwrap(), "")]);
    let limits = Limits {
        max_input_bytes: 100_000,
        ..Limits::default()
    };
    let formats: [(&dyn Encoder, &dyn Decoder); 3] = [
        (&DocxEncoder, &DocxDecoder),
        (&OdtEncoder, &OdtDecoder),
        (&EpubEncoder, &EpubDecoder),
    ];
    for (encoder, decoder) in formats {
        let few = write(encoder, vec![one.clone(); 3]);
        assert_eq!(blocks(decoder, &few, &limits).unwrap().len(), 3);
        let many = write(encoder, vec![one.clone(); 20]);
        assert!(many.len() < 20_000);
        let result = blocks(decoder, &many, &limits);
        assert!(matches!(result, Err(Error::LimitExceeded("input bytes"))));
    }
}
