//! What the encoder writes, read back by this crate's decoder. Not run here:
//! `pdftotext` 4.00 finds all the letters of 155 READMEs from crates.io, in
//! order, in the PDFs made from them.

use primateria_core::picture::to_url;
use primateria_core::{
    Block, DecodeContext, Decoder, Document, EncodeOptions, Encoder, Error, Image, ImageBuffer,
    Inline, Limits, Object, PixelFormat, Result, Span, Table,
};
use primateria_format_markdown::{MarkdownDecoder, MarkdownEncoder};
use primateria_format_pdf::{PdfDecoder, PdfEncoder};
use primateria_format_png::PngEncoder;

fn parse(markdown: &str) -> Object<'static> {
    let limits = Limits::default();
    let object = MarkdownDecoder.decode(markdown.as_bytes(), &DecodeContext::new(&limits));
    Object::Document(object.unwrap().document().unwrap().clone())
}

fn write(object: &Object<'_>) -> Result<Vec<u8>> {
    PdfEncoder.encode(object, &EncodeOptions::default())
}

fn document(blocks: Vec<Block>) -> Object<'static> {
    Object::Document(Document { blocks })
}

fn paragraph(text: &str) -> Block {
    Block::Paragraph(vec![Inline::Text(text.to_owned())])
}

/// The Markdown of what the decoder reads in the file.
fn read(pdf: &[u8]) -> String {
    let limits = Limits::default();
    let object = PdfDecoder
        .decode(pdf, &DecodeContext::new(&limits))
        .unwrap();
    let text = MarkdownEncoder.encode(&object, &EncodeOptions::default());
    String::from_utf8(text.unwrap()).unwrap()
}

fn pages(pdf: &[u8]) -> usize {
    let page = b"/Type /Page ";
    pdf.windows(page.len()).filter(|w| w == page).count()
}

/// Letters only: where lines and paragraphs end is up to the page.
fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

#[test]
fn reads_back() {
    let source = "\
# Relatório de março

Um parágrafo com **negrito**, *itálico*, `código (x)` e um
[link](https://example.com/a?b=1), que é comprido o bastante para passar da largura da
página — e “aspas”, € e reticências…

## Lista

1. Primeiro
2. Segundo
   - filho
   - outro filho

### Código

```
fn main() {
    print!(\"\\\\ (olá)\");
}
```

Fim.
";
    let joined = "\
Um parágrafo com **negrito**, *itálico*, `código (x)` e um [link](https://example.com/a?b=1), \
que é comprido o bastante para passar da largura da página — e “aspas”, € e reticências…";
    let back = read(&write(&parse(source)).unwrap());
    let (start, end) = (source.find("Um ").unwrap(), source.find("\n\n## ").unwrap());
    assert_eq!(back, source.replace(&source[start..end], joined));
}

#[test]
fn table_cells_in_order() {
    let source = "\
| Produto | Observação |
| --- | --- |
| Pão | assado na hora e servido quente, com queijo da serra e polvilho azedo de Minas Gerais |
| Café |
";
    let pdf = write(&parse(source)).unwrap();
    assert_eq!(letters(&read(&pdf)), letters(source));
}

/// Where text starts in the drawn page, in points from the left and the bottom.
fn place(content: &str, text: &str) -> (f64, f64) {
    let line = content
        .lines()
        .find(|l| l.contains(&format!("({text}) Tj")));
    let line = line.unwrap_or_else(|| panic!("{text}: {content}"));
    let place = line.split(" Td").next().unwrap().rsplit(' ');
    let place: Vec<f64> = place.take(2).map(|n| n.parse().unwrap()).collect();
    (place[1], place[0])
}

/// The rectangles drawn: from the left and the bottom, width and height.
fn rectangles(content: &str) -> Vec<[f64; 4]> {
    let numbers = |line: &str| {
        let numbers = line.split(" re").next()?.rsplit(' ').take(4);
        let numbers: Vec<f64> = numbers.map_while(|n| n.parse().ok()).collect();
        let [height, width, y, x] = numbers.try_into().ok()?;
        Some([x, y, width, height])
    };
    let lines = content.lines().filter(|line| line.contains(" re"));
    lines.filter_map(numbers).collect()
}

#[test]
fn table_columns_are_aligned() {
    let source = "\
| left | middle of it | right side |
| :--- | :-: | --: |
| a | b | c |
";
    let content = drawn(&write(&parse(source)).unwrap());
    let x = |text| place(&content, text).0;
    assert_eq!(x("a"), x("left"));
    // Letters of the same width.
    let middle = x("middle of it");
    assert!(x("b") > middle + 15.0, "{content}");
    assert!(x("c") > x("right side") + 30.0, "{content}");
    let right = rectangles(&content)
        .iter()
        .map(|r| r[0])
        .fold(0.0, f64::max);
    // 4 points from the line, and the letter is half of its 10.
    assert!((right - 9.0 - x("c")).abs() < 0.02, "{content}");
}

#[test]
fn merged_table_cells_have_the_room() {
    let cell = |text: &str| match text {
        "" => Vec::new(),
        text => vec![Inline::Text(text.to_owned())],
    };
    let rows = |rows: &[[&str; 3]]| -> Vec<Vec<Vec<Inline>>> {
        rows.iter().map(|row| row.map(cell).to_vec()).collect()
    };
    let span = |row, column, rows, columns| Span {
        row,
        column,
        rows,
        columns,
    };
    let wide = "a title that is as wide as the three columns below it are";
    let mut table = Table::new(
        true,
        rows(&[
            [wide, "", ""],
            ["one\ntwo\nthree\nfour", "x", "y"],
            ["", "z", "w"],
        ]),
    );
    table.spans = vec![span(0, 0, 1, 3), span(1, 0, 2, 1)];
    let pdf = write(&document(vec![Block::Table(table)])).unwrap();
    let content = drawn(&pdf);
    let at = |text| place(&content, text);
    // On one line, and the columns share what it needs.
    let (left, _) = at(wide);
    assert_eq!(at("one").0, left);
    assert!(
        at("x").0 > left + 50.0 && at("y").0 > at("x").0 + 50.0,
        "{content}"
    );
    // The text of the first column goes on beside the second row.
    assert_eq!(at("one").1, at("x").1);
    assert_eq!(at("two").1, at("z").1);
    assert!(at("four").1 < at("three").1);
    assert_eq!(
        letters(&read(&pdf)),
        letters(&format!("{wide}onetwothreefourxyzw"))
    );

    let rectangles = rectangles(&content);
    let (x, two) = (at("x").0 - 4.0, at("two").1);
    // No line between columns in the title, and none across the first column.
    let upright = |r: &&[f64; 4]| r[2] == 0.5 && r[3] > 0.5;
    let beside_title = rectangles.iter().filter(upright);
    let beside_title = beside_title.filter(|r| r[1] < at(wide).1 && r[1] + r[3] > at(wide).1);
    assert_eq!(beside_title.count(), 2, "{rectangles:?}");
    let between = |r: &&[f64; 4]| r[3] == 0.5 && r[1] > two && r[1] < at("one").1;
    let between: Vec<_> = rectangles.iter().filter(between).collect();
    assert!(
        !between.is_empty() && between.iter().all(|r| r[0] > x - 1.0),
        "{between:?}"
    );
}

#[test]
fn same_bytes_each_time() {
    let object = parse("# Título\n\n[a](b) *c*\n");
    assert_eq!(write(&object).unwrap(), write(&object).unwrap());
}

#[test]
fn cross_reference_table_points_at_the_objects() {
    let pdf = write(&parse("# a\n\n[b](c)\n")).unwrap();
    let find = |what: &[u8]| pdf.windows(what.len()).rposition(|w| w == what).unwrap();
    let tail = |at: usize| String::from_utf8(pdf[at..].to_vec()).unwrap();
    let table = tail(find(b"startxref")).lines().nth(1).unwrap().parse();
    let table = tail(table.unwrap());
    let mut entries = table.lines().skip(1);
    let count: usize = entries.next().unwrap()[2..].parse().unwrap();
    for (number, entry) in entries.take(count).enumerate().skip(1) {
        // Each is 20 bytes, with a space before the line's end.
        assert_eq!(entry.len(), 19);
        let start: usize = entry[..10].parse().unwrap();
        assert!(pdf[start..].starts_with(format!("{number} 0 obj\n").as_bytes()));
    }
}

/// What the last page draws.
fn last_page(pdf: &[u8]) -> String {
    let find = |what: &[u8]| pdf.windows(what.len()).rposition(|w| w == what).unwrap();
    let data = &pdf[find(b">>\nstream\n") + 10..find(b"\nendstream")];
    let content = miniz_oxide::inflate::decompress_to_vec_zlib(data).unwrap();
    String::from_utf8(content).unwrap()
}

#[test]
fn heading_moves_to_the_next_page_with_its_text() {
    let mut moved = 0;
    for lines in 20..40 {
        let mut blocks: Vec<Block> = (0..lines).map(|_| paragraph("x")).collect();
        let content = vec![Inline::Text("t".to_owned())];
        blocks.push(Block::Heading { level: 1, content });
        let alone = pages(&write(&document(blocks.clone())).unwrap());
        blocks.push(paragraph("y"));
        let pdf = write(&document(blocks)).unwrap();
        let last = last_page(&pdf);
        assert!(
            last.contains("(t) Tj") && last.contains("(y) Tj"),
            "{lines}"
        );
        moved += pages(&pdf) - alone;
    }
    assert!(moved > 0);
}

#[test]
fn soft_hyphens_are_left_out() {
    let pdf = write(&document(vec![paragraph("co\u{AD}op")])).unwrap();
    assert_eq!(read(&pdf), "coop\n");
}

#[test]
fn a_word_wider_than_the_page_is_split() {
    // Not after a hyphen, which the decoder would take for the split's.
    for word in ["x".repeat(1000), "x-".repeat(500)] {
        let pdf = write(&document(vec![paragraph(&word)])).unwrap();
        let read: String = read(&pdf).split_whitespace().collect();
        assert_eq!(read, word);
    }
}

#[test]
fn empty_documents_have_a_page() {
    for blocks in [vec![], vec![paragraph("")]] {
        assert_eq!(pages(&write(&document(blocks)).unwrap()), 1);
    }
}

#[test]
fn other_letters_and_symbols_read_back() {
    for text in [
        "Zażółć gęślą jaźń",
        "Ξεσκεπάζω την ψυχοφθόρα βδελυγμία",
        "Съешь ещё этих мягких булок",
        "a → b ⟶ c, x ≥ 2 ✓ ✗",
        "🦀 ok 🎉",
        "𝔪𝔞𝔦𝔩 (ツ) 10⁻⁹ ₹ 5 ① Ⅳ ℃",
    ] {
        assert_eq!(
            read(&write(&document(vec![paragraph(text)])).unwrap()).trim(),
            text
        );
    }
}

/// Joiners and variation selectors show nothing, and are still in the text.
#[test]
fn emoji_of_several_characters_are_kept() {
    let text = "👩\u{200D}💻 ⚠\u{FE0F} 🇧🇷 👍🏽";
    let read = read(&write(&document(vec![paragraph(text)])).unwrap());
    assert_eq!(read.trim(), text);
}

#[test]
fn styles_of_other_letters_read_back() {
    let source = "# Żółw → żaba\n\nTo **żółty** i *biały* słoń, `λ → μ`.\n";
    assert_eq!(read(&write(&parse(source)).unwrap()), source);
}

/// The line that makes letters bold would blot out emoji.
#[test]
fn only_letters_get_a_line_for_bold() {
    let bold = |text: &str| {
        let strong = Inline::Strong(vec![Inline::Text(text.to_owned())]);
        let pdf = write(&document(vec![Block::Paragraph(vec![strong])])).unwrap();
        last_page(&pdf).contains(" 2 Tr ")
    };
    assert!(bold("ż"));
    assert!(!bold("📦"));
}

#[test]
fn trees_in_code_keep_their_columns() {
    let source = "The files of this folder, and what is in them:\n\n```\nsrc\n├── lib.rs\n│   └── a.rs\n└── main.rs\n```\n";
    assert_eq!(read(&write(&parse(source)).unwrap()), source);
}

/// A file has a font only for what the fonts of every reader lack, and of that font only
/// the glyphs it shows.
#[test]
fn only_the_glyphs_shown_are_in_the_file() {
    let has_font = |pdf: &[u8]| pdf.windows(9).any(|w| w == b"FontFile2");
    let plain = write(&document(vec![paragraph("Olá “€”")])).unwrap();
    assert!(!has_font(&plain));
    let crab = write(&document(vec![paragraph("Olá “€” 🦀")])).unwrap();
    assert!(has_font(&crab));
    assert!(crab.len() < plain.len() + 4000, "{}", crab.len());
}

#[test]
fn scripts_without_glyphs_are_refused() {
    for text in ["日本", "שלום", "سلام", "हिन्दी", "\u{81}", "\u{1}"] {
        let result = write(&document(vec![paragraph(text)]));
        assert!(matches!(result, Err(Error::WouldLoseData(_))), "{text:?}");
    }
}

/// Each is quick only if the work grows with the size of the document.
#[test]
fn extreme_shapes() {
    let cell = |text: &str| vec![Inline::Text(text.to_owned())];
    let mut wide = vec![cell(""); 20_000];
    wide[0] = cell(&"y".repeat(100_000));
    let mut nested = paragraph("fundo");
    for i in 0..60 {
        nested = match i % 2 {
            0 => Block::Quote(vec![nested]),
            _ => Block::List {
                start: Some(u64::MAX),
                tight: true,
                items: vec![vec![nested], vec![]],
            },
        };
    }
    let table = |rows| Block::Table(Table::new(true, rows));
    let hyphens = paragraph(&"-".repeat(100_000));
    for block in [table(vec![wide]), table(vec![vec![]]), nested, hyphens] {
        write(&document(vec![block])).unwrap();
    }
}

fn picture(width: u32, height: u32) -> Inline {
    let data = vec![100; (width * height) as usize];
    let buffer = ImageBuffer::new(width, height, PixelFormat::Gray8, data).unwrap();
    let image = Object::Image(Image::new(buffer));
    let png = PngEncoder.encode(&image, &EncodeOptions::default());
    Inline::Image {
        url: to_url(&png.unwrap()).unwrap(),
        title: String::new(),
        alt: vec![Inline::Text("described".to_owned())],
        width: None,
        height: None,
    }
}

/// The content of all pages.
fn drawn(pdf: &[u8]) -> String {
    let start = b"<< /Filter /FlateDecode /Length ";
    let mut out = String::new();
    for at in (0..pdf.len()).filter(|&at| pdf[at..].starts_with(start)) {
        let head = &pdf[at..];
        let data = head.windows(7).position(|w| w == b"stream\n").unwrap() + 7;
        let content = miniz_oxide::inflate::decompress_to_vec_zlib(&head[data..]);
        out += &String::from_utf8_lossy(&content.unwrap());
    }
    out
}

#[test]
fn pictures_stand_in_their_lines() {
    let text = |text: &str| Inline::Text(text.to_owned());
    let line = vec![text("Before "), picture(40, 20), text(" after")];
    let link = Inline::Link {
        url: "https://example.com/".to_owned(),
        title: String::new(),
        content: vec![picture(40, 20)],
    };
    let pdf = write(&document(vec![
        Block::Paragraph(line),
        Block::Paragraph(vec![link]),
    ]));
    let pdf = pdf.unwrap();
    assert_eq!(read(&pdf), "Before after\n");
    let content = drawn(&pdf);
    // 40 pixels are 30 points; the line is as tall as the picture, whose foot is
    // the text's.
    assert!(content.contains("BT /F0 11 Tf 72 754.89 Td (Before ) Tj ET\nq 30 0 0 15 "));
    assert_eq!(content.matches(" 754.89 cm /I0 Do Q\n").count(), 1);
    assert_eq!(content.matches("/I0 Do").count(), 2);
    let file = String::from_utf8_lossy(&pdf).into_owned();
    assert_eq!(file.matches("/Subtype /Image").count(), 1);
    assert!(file.contains("/Rect [72 728.04 102 743.04]"), "{file}");
}

#[test]
fn large_pictures_fit() {
    let cell = |content| vec![content];
    let blocks = vec![
        Block::Paragraph(vec![picture(4000, 1000)]),
        Block::Paragraph(vec![picture(100, 4000)]),
        Block::Quote(vec![Block::Paragraph(vec![picture(4000, 1000)])]),
        Block::Table(Table::new(
            false,
            vec![vec![cell(picture(4000, 1000)), cell(picture(10, 10))]],
        )),
    ];
    let pdf = write(&document(blocks)).unwrap();
    assert_eq!(pages(&pdf), 3);
    let content = drawn(&pdf);
    for size in [
        "451.28 0 0 112.82",
        "16 0 0 640",
        "437.28 0 0 109.32",
        "217.64 0 0 54.41",
    ] {
        assert!(content.contains(&format!("q {size} ")), "{size}: {content}");
    }
}

#[test]
fn pictures_have_the_size_their_document_says() {
    let sized = |across, down| {
        let mut picture = picture(40, 20);
        if let Inline::Image { width, height, .. } = &mut picture {
            (*width, *height) = (across, down);
        }
        Block::Paragraph(vec![picture])
    };
    let blocks = vec![
        // With text: pictures alone have a page each, without margins.
        Block::Paragraph(vec![Inline::Text("Sizes".into())]),
        sized(Some(100), None),
        sized(None, Some(40)),
        sized(Some(40), Some(100)),
        sized(Some(10_000), Some(100)),
    ];
    let content = drawn(&write(&document(blocks)).unwrap());
    for size in ["75 0 0 37.5", "60 0 0 30", "30 0 0 75", "451.28 0 0 4.51"] {
        assert!(content.contains(&format!("q {size} ")), "{size}: {content}");
    }
    let alone = write(&document(vec![
        sized(Some(100), None),
        sized(Some(40), Some(100)),
    ]))
    .unwrap();
    assert_eq!(pages(&alone), 2);
    let alone = String::from_utf8_lossy(&alone).into_owned();
    for size in ["75 0 0 37.5", "30 0 0 75"] {
        assert!(alone.contains(&format!("q {size} ")), "{size}: {alone}");
    }
}

#[test]
fn what_cannot_be_shown_is_its_description() {
    let image = |url: &str| Inline::Image {
        url: url.to_owned(),
        title: String::new(),
        alt: vec![Inline::Text("described".to_owned())],
        width: None,
        height: None,
    };
    for url in [
        "data:image/png;base64,iVBORw0KGgo=",
        "data:image/gif;base64,R0lGODlh",
        "data:,",
    ] {
        let pdf = write(&document(vec![Block::Paragraph(vec![image(url)])])).unwrap();
        assert_eq!(read(&pdf), "described\n");
        assert!(!String::from_utf8_lossy(&pdf).contains("/Annot"));
    }
}

#[test]
fn a_picture_alone_has_the_page() {
    let page = |width, height| {
        let blocks = vec![Block::Paragraph(vec![picture(width, height)])];
        let pdf = write(&document(blocks)).unwrap();
        assert_eq!(pages(&pdf), 1);
        String::from_utf8_lossy(&pdf).into_owned()
    };
    // As large as fits, on its side for a wide one, and never enlarged.
    let tall = page(1000, 2000);
    assert!(tall.contains("/MediaBox [0 0 595.28 841.89]"), "{tall}");
    assert!(
        tall.contains("q 420.94 0 0 841.89 87.17 0 cm /I0 Do Q"),
        "{tall}"
    );
    let wide = page(2000, 1000);
    assert!(wide.contains("/MediaBox [0 0 841.89 595.28]"), "{wide}");
    assert!(
        wide.contains("q 841.89 0 0 420.94 0 87.17 cm /I0 Do Q"),
        "{wide}"
    );
    let small = page(100, 200);
    assert!(
        small.contains("q 75 0 0 150 260.14 345.94 cm /I0 Do Q"),
        "{small}"
    );
}
