//! `pdf-libreoffice.pdf` (LibreOffice 24.2), `pdf-edge.pdf` (Edge 159, the engine
//! of Chrome) and `pdf-typst.pdf` (Typst 0.11) are the same document,
//! `pdf-source.md`, which pandoc 3.4 made into DOCX, HTML and Typst. Each `.md`
//! is what the decoder reads from the PDF of that name, checked by eye against
//! the source. Edge draws its bullets as shapes, so its list has none.

use primateria_core::{
    Confidence, DecodeContext, Decoder, Document, EncodeOptions, Encoder, Error, Limits, Object,
    Probe, Result,
};
use primateria_format_markdown::MarkdownEncoder;
use primateria_format_pdf::{PdfDecoder, PdfProbe};

const LIBREOFFICE: &[u8] = include_bytes!("fixtures/pdf-libreoffice.pdf");
const EDGE: &[u8] = include_bytes!("fixtures/pdf-edge.pdf");
const TYPST: &[u8] = include_bytes!("fixtures/pdf-typst.pdf");

fn decode(input: &[u8]) -> Result<Document> {
    match PdfDecoder.decode(input, &DecodeContext::new(&Limits::default()))? {
        Object::Document(document) => Ok(document),
        other => panic!("{other:?}"),
    }
}

fn markdown(input: &[u8]) -> String {
    let document = Object::Document(decode(input).unwrap());
    let text = MarkdownEncoder.encode(&document, &EncodeOptions::default());
    String::from_utf8(text.unwrap()).unwrap()
}

/// `text` at a place, in Helvetica (F1), Helvetica-Bold (F2) or Courier (F3).
fn at(font: &str, size: f64, x: f64, y: f64, text: &str) -> String {
    format!("BT /{font} {size} Tf {x} {y} Td ({text}) Tj ET\n")
}

/// Lines of body text 14 points apart.
fn lines(x: f64, y: f64, lines: &[&str]) -> String {
    let line = |(i, text): (usize, &&str)| at("F1", 12.0, x, y - 14.0 * i as f64, text);
    lines.iter().enumerate().map(line).collect()
}

const FONTS: &str = "/Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica \
    /Encoding /WinAnsiEncoding >> /F2 << /Type /Font /Subtype /Type1 \
    /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >> \
    /F3 << /Type /Font /Subtype /Type1 /BaseFont /Courier >> >>";

/// A file of these objects, numbered from 1. The first is the catalog.
fn file(objects: &[String]) -> Vec<u8> {
    let mut out = String::from("%PDF-1.4\n");
    for (i, object) in objects.iter().enumerate() {
        out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
    }
    (out + "trailer << /Root 1 0 R >>\n%%EOF\n").into_bytes()
}

fn stream(content: &str) -> String {
    format!(
        "<< /Length {} >>\nstream\n{content}\nendstream",
        content.len()
    )
}

/// The objects of a file with these pages; pages are objects 3, 5, 7...
fn objects(pages: &[String]) -> Vec<String> {
    let kids: String = (0..pages.len())
        .map(|i| format!("{} 0 R ", 3 + 2 * i))
        .collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!("<< /Type /Pages /Kids [{kids}] /Resources << {FONTS} >> >>"),
    ];
    for (i, page) in pages.iter().enumerate() {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /Contents {} 0 R >>",
            4 + 2 * i
        ));
        objects.push(stream(page));
    }
    objects
}

fn pdf(pages: &[String]) -> Vec<u8> {
    file(&objects(pages))
}

fn page(content: &str) -> String {
    markdown(&pdf(&[content.to_owned()]))
}

#[test]
fn reads_the_same_document_from_three_producers() {
    let clean = |text: &str| text.replace("\r\n", "\n");
    assert_eq!(
        markdown(LIBREOFFICE),
        clean(include_str!("fixtures/pdf-libreoffice.md"))
    );
    assert_eq!(markdown(EDGE), clean(include_str!("fixtures/pdf-edge.md")));
    assert_eq!(
        markdown(TYPST),
        clean(include_str!("fixtures/pdf-typst.md"))
    );
}

#[test]
fn probes_by_the_header() {
    assert_eq!(PdfProbe.probe(LIBREOFFICE), Confidence::Certain);
    assert_eq!(PdfProbe.probe(b"\n\n%PDF-1.7"), Confidence::Weak);
    assert_eq!(PdfProbe.probe(b"PDF"), Confidence::No);
    assert_eq!(PdfProbe.probe(b""), Confidence::No);
    let mut late = vec![b' '; 1020];
    late.extend(b"%PDF-1.4");
    assert_eq!(PdfProbe.probe(&late), Confidence::No);
    let mut shifted = b"junk\n".to_vec();
    shifted.extend(pdf(&[at("F1", 12.0, 72.0, 700.0, "Ola")]));
    assert_eq!(markdown(&shifted), "Ola\n");
}

#[test]
fn wrapped_lines_join_and_short_ones_break() {
    let text = lines(
        72.0,
        700.0,
        &[
            "The first line runs on to the",
            "second.",
            "Then a new one starts here,",
        ],
    );
    let expected = "The first line runs on to the second.\\\nThen a new one starts here,\n";
    assert_eq!(page(&text), expected);
}

#[test]
fn wide_gaps_and_first_line_indents_start_paragraphs() {
    let text = lines(
        72.0,
        700.0,
        &["One line of text that is long", "and its end"],
    ) + &lines(
        72.0,
        650.0,
        &["Another line of text as long", "and its end"],
    );
    let expected =
        "One line of text that is long and its end\n\nAnother line of text as long and its end\n";
    assert_eq!(page(&text), expected);

    let text = at("F1", 12.0, 90.0, 700.0, "A paragraph starts indented and")
        + &lines(
            72.0,
            686.0,
            &[
                "goes on at the margin of the page,",
                "line after line of the same width.",
            ],
        )
        + &at("F1", 12.0, 90.0, 658.0, "The next one does so as well and")
        + &lines(72.0, 644.0, &["goes on at the margin of the page."]);
    assert_eq!(page(&text).matches("\n\n").count(), 1);
}

#[test]
fn hyphens_go_only_when_they_split_a_word() {
    // "well-known" and "information" are elsewhere in the text.
    let text = lines(
        72.0,
        700.0,
        &[
            "This is a well-known piece of information, and the infor-",
            "mation in it is not only useful here, it is also so well-",
            "known that nobody would ask again about 2019\\226",
            "2021 or anything else like it.",
        ],
    );
    let expected = "This is a well-known piece of information, and the information in it is not \
                    only useful here, it is also so well-known that nobody would ask again about \
                    2019–2021 or anything else like it.\n";
    assert_eq!(page(&text), expected);

    // "one" and "line" are words of the text, "speci" and "fied" are not.
    let text = lines(
        72.0,
        700.0,
        &[
            "All but one was speci-",
            "fied on a line, a one-",
            "line text of its own.",
        ],
    );
    let expected = "All but one was specified on a line, a one-line text of its own.\n";
    assert_eq!(page(&text), expected);
}

#[test]
fn larger_text_is_a_heading_and_fixed_width_text_code() {
    let text = at("F2", 24.0, 72.0, 750.0, "Title")
        + &at("F2", 16.0, 72.0, 720.0, "Part")
        + &lines(
            72.0,
            700.0,
            &["Some text of the body, longer than the code below."],
        )
        + &at("F3", 10.0, 72.0, 670.0, "if x {")
        + &at("F3", 10.0, 96.0, 658.0, "y\\(\\)")
        + &at("F3", 10.0, 72.0, 646.0, "}");
    let expected = "# Title\n\n## Part\n\nSome text of the body, longer than the code below.\n\n\
                    ```\nif x {\n    y()\n}\n```\n";
    assert_eq!(page(&text), expected);
}

#[test]
fn a_text_that_is_mostly_code_still_has_code_blocks() {
    let text = lines(72.0, 700.0, &["The program:"])
        + &at(
            "F3",
            12.0,
            72.0,
            672.0,
            "print\\(1\\); print\\(2\\); print\\(3\\);",
        )
        + &at("F3", 12.0, 72.0, 658.0, "exit\\(\\);");
    let expected = "The program:\n\n```\nprint(1); print(2); print(3);\nexit();\n```\n";
    assert_eq!(page(&text), expected);
}

#[test]
fn lists_nest_and_keep_their_numbers() {
    let bullet = |x: f64, y: f64, mark: &str, text: &str| {
        at("F1", 12.0, x, y, mark) + &at("F1", 12.0, x + 18.0, y, text)
    };
    let text = lines(72.0, 714.0, &["The list, after a line of body text:"])
        + &bullet(90.0, 700.0, "\\225", "one")
        + &bullet(108.0, 686.0, "\\226", "inner")
        + &bullet(90.0, 672.0, "\\225", "two, which is so long that it")
        + &at("F1", 12.0, 108.0, 658.0, "needs a second line")
        + &bullet(90.0, 620.0, "3.", "three")
        + &bullet(90.0, 606.0, "4.", "four")
        + &lines(72.0, 570.0, &["1988. was a year, not an item"]);
    let markdown = page(&text);
    let expected = "The list, after a line of body text:\n\n- one\n  - inner\n- two, which is so \
                    long that it needs a second line\n\n3. three\n4. four\n";
    assert!(markdown.starts_with(expected), "{markdown}");
    assert!(
        markdown.ends_with("\n1988\\. was a year, not an item\n"),
        "{markdown}"
    );
}

#[test]
fn a_list_goes_on_at_its_level_in_the_next_column() {
    let item = |x: f64, y: f64, text: &str| {
        at("F1", 12.0, x, y, "\\225") + &at("F1", 12.0, x + 12.0, y, text)
    };
    let text = item(72.0, 100.0, "one") + &item(72.0, 86.0, "two") + &item(320.0, 700.0, "three");
    assert_eq!(page(&text), "- one\n- two\n- three\n");
}

#[test]
fn sentences_run_on_to_the_next_page_and_column() {
    let first = lines(
        72.0,
        100.0,
        &[
            "Columns are read one after the",
            "other, and a sentence that is",
        ],
    );
    let column = lines(
        320.0,
        700.0,
        &[
            "not over at the end of one goes",
            "on in the next and then on the",
        ],
    );
    let second = lines(
        72.0,
        700.0,
        &["next page.", "Done.", "This is the longest line there."],
    );
    let expected = "Columns are read one after the other, and a sentence that is not over at the \
                    end of one goes on in the next and then on the next page.\\\nDone.\\\nThis is the longest line there.\n";
    assert_eq!(markdown(&pdf(&[first + &column, second])), expected);
}

#[test]
fn text_shown_late_goes_where_it_is_on_the_page() {
    let text = lines(72.0, 700.0, &["The code:"])
        + &lines(72.0, 600.0, &["The text after it, which is shown first."])
        + &at("F3", 10.0, 72.0, 660.0, "let a = 1;")
        + &at("F3", 10.0, 72.0, 648.0, "let b = 2;");
    let expected = "The code:\n\n```\nlet a = 1;\nlet b = 2;\n```\n\n\
                    The text after it, which is shown first.\n";
    assert_eq!(page(&text), expected);
}

#[test]
fn cells_of_a_row_are_words_of_one_line() {
    let row = |y: f64, cells: [&str; 2]| {
        at("F1", 12.0, 72.0, y, cells[0]) + &at("F1", 12.0, 300.0, y, cells[1])
    };
    let text = row(700.0, ["Paint", "840"]) + &row(686.0, ["Nails", "95"]);
    assert_eq!(page(&text), "Paint 840\\\nNails 95\n");
}

#[test]
fn spaces_come_from_gaps_and_from_kerning() {
    let text = "BT /F1 12 Tf 72 700 Td [(W) 60 (orld) -300 (peace)] TJ 5 Tw ( and  more) Tj ET";
    assert_eq!(page(text), "World peace and more\n");
    // Letter by letter, and turned a quarter.
    let text = "BT /F1 12 Tf 0 1 -1 0 300 100 Tm (Turned) Tj 45 0 Td (text) Tj ET";
    assert_eq!(page(text), "Turned text\n");
}

#[test]
fn marked_content_replaces_text_and_leaves_out_artifacts() {
    let text = "/Artifact << /Type /Pagination >> BDC ".to_owned()
        + &at("F1", 12.0, 72.0, 760.0, "Page 1")
        + "EMC /Span << /ActualText (office) >> BDC "
        + &at("F1", 12.0, 72.0, 700.0, "o##ce")
        + "EMC";
    assert_eq!(page(&text), "office\n");
}

#[test]
fn forms_inline_images_and_links() {
    let content = "q 1 0 0 1 72 0 cm /X Do Q BI /W 1 /H 1 /BPC 8 /CS /G ID \x01(EI) EI ".to_owned()
        + &at("F1", 12.0, 72.0, 600.0, "See the site now");
    let mut objects = objects(&[content]);
    let page =
        "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /XObject << /X 5 0 R >> ";
    objects[2] = page.to_owned()
        + FONTS
        + " >> /Annots [<< /Subtype /Link /Rect [94 595 136 612] /A << /S /URI \
           /URI (https://example.org/) >> >>] >>";
    let form = at("F1", 12.0, 0.0, 700.0, "From a form");
    objects.push(stream(&form).replacen("<<", "<< /Type /XObject /Subtype /Form", 1));
    let expected = "From a form\n\nSee [the site](https://example.org/) now\n";
    assert_eq!(markdown(&file(&objects)), expected);
}

#[test]
fn the_last_version_of_an_object_counts() {
    let mut input = pdf(&[at("F1", 12.0, 72.0, 700.0, "Old")]);
    let new = stream(&at("F1", 12.0, 72.0, 700.0, "New"));
    input.extend(format!("4 0 obj\n{new}\nendobj\ntrailer << /Root 1 0 R >>\n").bytes());
    assert_eq!(markdown(&input), "New\n");
}

#[test]
fn a_file_without_a_trailer_opens() {
    let input = pdf(&[at("F1", 12.0, 72.0, 700.0, "Text")]);
    let end = input.windows(7).position(|w| w == b"trailer").unwrap();
    assert_eq!(markdown(&input[..end]), "Text\n");
}

#[test]
fn reads_object_streams_and_filters() {
    // Objects 1 and 2 are inside object 9, the text is in ASCIIHex.
    let packed = "1 0 2 34 << /Type /Catalog /Pages 2 0 R >> << /Type /Pages /Kids [3 0 R] >>";
    let text: String = at("F1", 12.0, 72.0, 700.0, "Packed")
        .bytes()
        .map(|b| format!("{b:02x}"))
        .collect();
    let input = format!(
        "%PDF-1.5\n9 0 obj\n<< /Type /ObjStm /N 2 /First 9 /Length {} >>\nstream\n{packed}\n\
         endstream\nendobj\n3 0 obj\n<< /Type /Page /Resources << {FONTS} >> /Contents 4 0 R >>\n\
         endobj\n4 0 obj\n<< /Filter /ASCIIHexDecode /Length {} >>\nstream\n{text}>\nendstream\n\
         endobj\n5 0 obj\n<< /Type /XRef /Root 1 0 R /Length 0 >>\nstream\n\nendstream\nendobj\n",
        packed.len(),
        text.len() + 1,
    );
    assert_eq!(markdown(input.as_bytes()), "Packed\n");
}

#[test]
fn what_it_cannot_read_is_an_error() {
    let unsupported = |input: &[u8], what: &str| {
        let result = decode(input);
        assert!(
            matches!(result, Err(Error::UnsupportedFeature(w)) if w == what),
            "{result:?}"
        );
    };
    unsupported(
        &pdf(&["0 0 10 10 re f".into()]),
        "pdf: no text (scanned pages need OCR)",
    );

    let text = at("F1", 12.0, 72.0, 700.0, "Text");
    let mut encrypted = pdf(&[text.clone()]);
    encrypted.extend(b"trailer << /Root 1 0 R /Encrypt << /Filter /Standard >> >>");
    unsupported(&encrypted, "pdf: encrypted file");

    let with_font = |font: &str| {
        let mut objects = objects(&[text.clone()]);
        objects[1] = format!("<< /Kids [3 0 R] /Resources << /Font << /F1 << {font} >> >> >> >>");
        file(&objects)
    };
    let descendant = "/DescendantFonts [<< /Subtype /CIDFontType2 /BaseFont /A >>]";
    let no_map = format!("/Subtype /Type0 /BaseFont /A /Encoding /Identity-H {descendant}");
    unsupported(&with_font(&no_map), "pdf: font without a Unicode map");
    let vertical = format!("/Subtype /Type0 /BaseFont /A /Encoding /Identity-V {descendant}");
    unsupported(&with_font(&vertical), "pdf: vertical text");
}

#[test]
fn damage_is_an_error() {
    let corrupt = |input: &[u8]| {
        let result = decode(input);
        assert!(matches!(result, Err(Error::Corrupt(_))), "{result:?}");
    };
    let text = at("F1", 12.0, 72.0, 700.0, "Text");
    corrupt(b"");
    corrupt(b"%PDF-1.4\n");
    let without = |i: usize| {
        let mut objects = objects(&[text.clone()]);
        objects[i] = "null".into();
        file(&objects)
    };
    for i in 0..4 {
        corrupt(&without(i));
    }
    let mut looped = objects(&[text.clone()]);
    looped[2] = "<< /Kids [2 0 R] >>".into();
    corrupt(&file(&looped));
}

#[test]
fn limits_hold() {
    let input = pdf(&[at("F1", 12.0, 72.0, 700.0, "Text")]);
    let with = |limits: Limits| {
        PdfDecoder
            .decode(&input, &DecodeContext::new(&limits))
            .map(|_| ())
    };
    let bytes = |max_input_bytes| Limits {
        max_input_bytes,
        ..Limits::default()
    };
    assert!(with(bytes(input.len())).is_ok());
    let limits = bytes(input.len() - 1);
    assert!(matches!(with(limits), Err(Error::LimitExceeded(_))));
    let limits = Limits {
        max_data_nodes: 20,
        ..Limits::default()
    };
    assert!(matches!(with(limits), Err(Error::LimitExceeded(_))));

    // A form that shows itself.
    let form = |next: usize, content: &str| {
        let head = format!("<< /Subtype /Form /Resources << /XObject << /A {next} 0 R >> >>");
        stream(content).replacen("<<", &head, 1)
    };
    let mut objects = objects(&["/A Do".into()]);
    objects[1] = "<< /Kids [3 0 R] /Resources << /XObject << /A 5 0 R >> >> >>".into();
    let mut looped = objects.clone();
    looped.push(form(5, "/A Do"));
    let result = decode(&file(&looped));
    assert!(
        matches!(result, Err(Error::LimitExceeded("pdf: nested forms"))),
        "{result:?}"
    );
    // Twenty forms that each show the next one twice.
    objects.extend((6..26).map(|next| form(next, "/A Do /A Do")));
    let limits = bytes(100_000);
    let input = file(&objects);
    let result = PdfDecoder.decode(&input, &DecodeContext::new(&limits));
    assert!(
        matches!(result, Err(Error::LimitExceeded("input bytes"))),
        "{result:?}"
    );
}

#[test]
fn hostile_input_never_panics() {
    let text = lines(72.0, 700.0, &["\\225 One", "1. Two", "three-", "four"])
        + "/Span << /ActualText <FEFF0041> >> BDC (x) Tj EMC [(a) 5 (b)] TJ";
    let small = pdf(&[text.clone(), text]);
    for end in 0..small.len() {
        let _ = decode(&small[..end]);
    }
    for i in 0..small.len() {
        let mut bad = small.clone();
        for byte in [0, 0xFF, b'(', b'<', b'9', small[i] ^ 1] {
            bad[i] = byte;
            let _ = decode(&bad);
        }
    }
    for real in [LIBREOFFICE, EDGE, TYPST] {
        for i in (0..real.len()).step_by(real.len() / 12) {
            let _ = decode(&real[..i]);
            let mut bad = real.to_vec();
            bad[i] ^= 0x55;
            let _ = decode(&bad);
        }
    }
}
