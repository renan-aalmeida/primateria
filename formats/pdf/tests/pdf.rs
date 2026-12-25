//! `pdf-libreoffice.pdf` (LibreOffice 24.2), `pdf-edge.pdf` (Edge 159, the engine
//! of Chrome) and `pdf-typst.pdf` (Typst 0.11) are the same document,
//! `pdf-source.md`, which pandoc 3.4 made into DOCX, HTML and Typst. Each `.md`
//! is what the decoder reads from the PDF of that name, checked by eye against
//! the source. Edge draws its bullets as shapes, so its list has none.

use primateria_core::{
    Block, Confidence, DecodeContext, Decoder, Document, EncodeOptions, Encoder, Error, Inline,
    Limits, Object, Probe, Result, Table,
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

/// Rows of cells, each at its place, in the order that producers write them. The first
/// is in bold.
fn cells(y: f64, drop: f64, xs: &[f64], rows: &[&[&str]]) -> String {
    let mut out = String::new();
    for (row, cells) in rows.iter().enumerate() {
        for (x, text) in xs.iter().zip(*cells) {
            for (line, text) in text.split('\n').enumerate() {
                let y = y - drop * row as f64 - 13.0 * line as f64;
                let font = if row == 0 { "F2" } else { "F1" };
                if !text.is_empty() {
                    out += &at(font, 11.0, *x, y, text);
                }
            }
        }
    }
    out
}

const PEOPLE: &[&[&str]] = &[
    &["Name", "Born", "Notes"],
    &["Ana", "1990", "Signs every order\nabove a thousand"],
    &["Lu", "1985", ""],
    &["", "2001", "Open"],
];
const PEOPLE_TABLE: &str = "| Name | Born | Notes |\n| --- | --- | --- |\n\
    | Ana | 1990 | Signs every order above a thousand |\n| Lu | 1985 |  |\n|  | 2001 | Open |\n";

#[test]
fn columns_that_line_up_are_a_table() {
    let text = "This paragraph is above the table and goes over all of its columns.";
    let above = at("F1", 11.0, 72.0, 730.0, text);
    let below = at("F1", 11.0, 72.0, 560.0, text);
    let table = cells(700.0, 32.0, &[72.0, 130.0, 190.0], PEOPLE);
    let expected = format!("{text}\n\n{PEOPLE_TABLE}\n{text}\n");
    assert_eq!(page(&(above + &table + &below)), expected);
}

#[test]
fn a_table_goes_on_with_its_header_on_the_next_page() {
    let rows = |from: usize| -> String {
        let row = |n: usize| {
            let y = 700.0 - 20.0 * (n - from) as f64;
            let (left, right) = (format!("Name {n}"), format!("City {n}"));
            at("F1", 11.0, 72.0, y, &left) + &at("F1", 11.0, 200.0, y, &right)
        };
        let header = at("F2", 11.0, 72.0, 720.0, "Name") + &at("F2", 11.0, 200.0, 720.0, "City");
        (from..from + 4).fold(header, |page, n| page + &row(n))
    };
    let expected = (1..9).fold("| Name | City |\n| --- | --- |\n".to_owned(), |table, n| {
        table + &format!("| Name {n} | City {n} |\n")
    });
    assert_eq!(markdown(&pdf(&[rows(1), rows(5)])), expected);
}

#[test]
fn a_row_cut_by_the_end_of_the_page_is_one() {
    let xs = [72.0, 130.0, 190.0];
    let top = cells(
        200.0,
        20.0,
        &xs,
        &[
            &["Name", "Born", "Notes"],
            &["Ana", "1990", "Signs every order"],
            &["Lu", "1985", "Reads the mail and"],
        ],
    );
    // The number of the page is after the table.
    let top = top + &at("F1", 11.0, 300.0, 40.0, "- 1 -");
    let bottom = at("F1", 11.0, 190.0, 720.0, "sends the replies")
        + &cells(
            700.0,
            20.0,
            &xs,
            &[
                &["Bia", "2001", "Rests"],
                &["Caio", "2003", "Cooks"],
                &["Davi", "2004", "Drives"],
            ],
        );
    assert_eq!(
        texts(&table(&pdf(&[top, bottom]))),
        [
            ["Name", "Born", "Notes"],
            ["Ana", "1990", "Signs every order"],
            ["Lu", "1985", "Reads the mail and sends the replies"],
            ["Bia", "2001", "Rests"],
            ["Caio", "2003", "Cooks"],
            ["Davi", "2004", "Drives"],
        ]
    );
}

#[test]
fn cells_can_be_in_the_middle() {
    // The headers are in the middle of their columns, and the short cells of the second
    // row are in the middle of the tall one, which comes last.
    let text = [
        (110.0, 700.0, "Kind"),
        (230.0, 700.0, "What it does"),
        (72.0, 673.0, "a"),
        (200.0, 680.0, "Goes over two lines of"),
        (200.0, 667.0, "text in its column"),
        (72.0, 640.0, "b"),
        (200.0, 640.0, "Fits in one"),
        (72.0, 620.0, "c"),
        (200.0, 620.0, "Fits too"),
    ];
    let text: String = text
        .iter()
        .map(|&(x, y, text)| at("F1", 11.0, x, y, text))
        .collect();
    assert_eq!(
        texts(&table(&pdf(&[text]))),
        [
            ["Kind", "What it does"],
            ["a", "Goes over two lines of text in its column"],
            ["b", "Fits in one"],
            ["c", "Fits too"],
        ]
    );
}

#[test]
fn a_table_can_come_right_after_a_list() {
    let list: &[&[&str]] = &[
        &["1.", "Paint the wall that is next to the door"],
        &["2.", "Buy nails for the frame of the windows"],
        &["3.", "Rest"],
    ];
    let rows: &[&[&str]] = &[&["Item", "Price"], &["Ink", "12"], &["Nails", "5"]];
    let content =
        cells(700.0, 20.0, &[72.0, 90.0], list) + &cells(630.0, 20.0, &[150.0, 260.0], rows);
    assert_eq!(texts(&table(&pdf(&[content]))), rows);
}

#[test]
fn rows_at_the_end_of_a_page_are_of_the_table_that_goes_on() {
    let xs = [72.0, 200.0];
    let head = cells(80.0, 20.0, &xs, &[&["Name", "City"], &["Ana", "Recife"]]);
    // Few rows are enough on the last page too, and in all of them the text is regular.
    let regular = |rows| cells(740.0, 20.0, &xs, rows).replace("/F2", "/F1");
    let middle = regular(&[
        &["Lu", "Natal"],
        &["Bia", "Olinda"],
        &["Caio", "Belo Jardim"],
    ]);
    let last = regular(&[&["Davi", "Caruaru"]]);
    let after = lines(
        72.0,
        600.0,
        &["The text after the table goes on over both columns."],
    );
    let expected = "| Name | City |\n| --- | --- |\n| Ana | Recife |\n| Lu | Natal |\n\
        | Bia | Olinda |\n| Caio | Belo Jardim |\n| Davi | Caruaru |\n\n\
        The text after the table goes on over both columns.\n";
    assert_eq!(markdown(&pdf(&[head, middle, last + &after])), expected);
}

#[test]
fn rows_can_be_far_apart() {
    // As where a row between two others is empty.
    let rows: &[&[&str]] = &[&["Name", "City"], &["Ana", "Recife"], &["Lu", "Natal"]];
    assert_eq!(
        page(&cells(700.0, 52.0, &[72.0, 200.0], rows)),
        "| Name | City |\n| --- | --- |\n| Ana | Recife |\n| Lu | Natal |\n"
    );
}

#[test]
fn cells_can_be_code() {
    let rows: &[&[&str]] = &[
        &["Name", "Value"],
        &["home", "$HOME"],
        &["cache", "$XDG_CACHE"],
        &["data", "$XDG_DATA"],
    ];
    let text = "Most of the text of this page is not code, or else code is not special.";
    let content = at("F1", 11.0, 72.0, 730.0, text)
        + &cells(700.0, 20.0, &[72.0, 200.0], rows).replace("/F1", "/F3");
    assert_eq!(
        page(&content).trim_start_matches(text).trim_start(),
        "| Name | Value |\n| --- | --- |\n| `home` | `$HOME` |\n\
         | `cache` | `$XDG_CACHE` |\n| `data` | `$XDG_DATA` |\n"
    );
}

#[test]
fn grids_that_almost_line_up_keep_their_columns() {
    // Two on one page, the second two points to the right.
    let grid = |x: f64, y: f64| {
        let across = (0..3).map(|n| (x, y - 20.0 * f64::from(n), 200.6, 0.0));
        let down = (0..3).map(|n| (x + 100.0 * f64::from(n), y + 0.5, 0.0, -41.0));
        let lines = across.chain(down);
        let lines = lines
            .map(|(x, y, width, height)| format!("{x} {y} m {} {} l S\n", x + width, y + height));
        let rows: &[&[&str]] = &[&["a", "b"], &["c", "d"]];
        lines.collect::<String>() + &cells(y - 14.0, 20.0, &[x + 5.0, x + 105.0], rows)
    };
    let blocks = decode(&pdf(&[grid(70.0, 700.0) + &grid(72.0, 600.0)]));
    for block in blocks.unwrap().blocks {
        let Block::Table(table) = block else {
            panic!("{block:?}");
        };
        assert_eq!(texts(&table), [["a", "b"], ["c", "d"]]);
    }
}

/// The first table of a file.
fn table(input: &[u8]) -> Table {
    let blocks = decode(input).unwrap().blocks;
    let mut tables = blocks.into_iter().filter_map(|block| match block {
        Block::Table(table) => Some(table),
        _ => None,
    });
    tables.next().expect("no table")
}

/// The merged cells of a table: row, column, rows and columns.
fn spans(table: &Table) -> Vec<[usize; 4]> {
    let spans = table.spans.iter();
    spans
        .map(|span| [span.row, span.column, span.rows, span.columns])
        .collect()
}

/// The texts of the cells, without their look.
fn texts(table: &Table) -> Vec<Vec<String>> {
    fn text(cell: &[Inline]) -> String {
        let part = |part: &Inline| match part {
            Inline::Text(text) => text.clone(),
            Inline::Strong(content) => text(content),
            other => panic!("{other:?}"),
        };
        cell.iter().map(part).collect()
    }
    let row = |row: &Vec<Vec<Inline>>| row.iter().map(|cell| text(cell)).collect();
    table.rows.iter().map(row).collect()
}

#[test]
fn drawn_lines_make_a_grid_with_merged_cells() {
    // Three columns and three rows; the first cell goes over two columns, and the last
    // column's second over two rows.
    let grid =
        "0.5 w 70 640 m 370 640 l 70 660 m 270 660 l 70 680 m 370 680 l 70 700 300 -60 re S\n\
        170 680 m 170 640 l S 270 700 m 270 640 l S\n";
    let text = [
        (75.0, 686.0, "Wide"),
        (275.0, 686.0, "C"),
        (75.0, 666.0, "a"),
        (175.0, 666.0, "b"),
        (275.0, 653.0, "tall"),
        (75.0, 646.0, "d"),
        (175.0, 646.0, "e"),
    ];
    let text: String = text
        .iter()
        .map(|&(x, y, text)| at("F1", 11.0, x, y, text))
        .collect();
    let table = table(&pdf(&[grid.to_owned() + &text]));
    let expected = [["Wide", "", "C"], ["a", "b", "tall"], ["d", "e", ""]];
    assert_eq!(texts(&table), expected);
    assert_eq!(spans(&table), [[0, 0, 1, 2], [1, 2, 2, 1]]);
}

#[test]
fn rows_between_two_drawn_lines_stay_apart() {
    // Filled lines around the table, under its header and between its columns.
    let lines = "70 710 200 0.6 re 70 690 200 0.6 re 70 620 200 0.6 re f\n\
        70 620 0.6 90 re 160 620 0.6 90 re 270 620 0.6 90 re f\n";
    let rows: &[&[&str]] = &[
        &["Item", "Price"],
        &["Ink", "12"],
        &["Nails", "5"],
        &["Wire", "7"],
    ];
    let table = table(&pdf(&[
        lines.to_owned() + &cells(696.0, 20.0, &[75.0, 165.0], rows)
    ]));
    assert_eq!(texts(&table), rows);
}

/// A file whose tags say what is in the table of its page. `K` of each cell is the
/// marked content with the cell's number.
fn tagged(content: &str, rows: &[&[&str]]) -> Vec<u8> {
    let mut objects = objects(&[content.to_owned()]);
    let mut id = 0;
    let mut row = |cells: &&[&str]| {
        let mut cell = |kind: &&str| {
            id += 1;
            format!("<< /S /{kind} /K {} >>", id - 1)
        };
        format!(
            "<< /S /TR /K [{}] >>",
            cells.iter().map(&mut cell).collect::<String>()
        )
    };
    let rows: String = rows.iter().map(&mut row).collect();
    objects[0] = "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 5 0 R >>".to_owned();
    objects.push(format!(
        "<< /RoleMap << /Grid /Table >> /K << /S /Document /Pg 3 0 R /K [ << /S /Grid /K [ \
        << /S /THead /K [{rows}] >> ] >> ] >> >>"
    ));
    file(&objects)
}

/// Marked content with the identifiers from 0 on.
fn marked(texts: &[(f64, f64, &str)]) -> String {
    let text = |(id, &(x, y, text)): (usize, &(f64, f64, &str))| {
        format!(
            "/P << /MCID {id} >> BDC {}EMC\n",
            at("F1", 11.0, x, y, text)
        )
    };
    texts.iter().enumerate().map(text).collect()
}

#[test]
fn tags_say_what_is_in_each_cell() {
    let content = marked(&[
        (72.0, 700.0, "Wide"),
        (200.0, 700.0, "Tall"),
        // So close that only the tags tell them apart.
        (72.0, 680.0, "a"),
        (79.0, 680.0, "b"),
    ]);
    let input = tagged(
        &content,
        &[
            &[
                "TH /A << /O /Table /ColSpan 2 >>",
                "TH /A [ << /RowSpan 2 >> 0 ]",
            ],
            &["TD", "TD"],
        ],
    );
    let table = table(&input);
    assert_eq!(texts(&table), [["Wide", "", "Tall"], ["a", "b", ""]]);
    assert_eq!(spans(&table), [[0, 0, 1, 2], [0, 2, 2, 1]]);
    assert!(table.header);

    // Text in a frame is one cell, and what comes after the table is not in it.
    let content = marked(&[(72.0, 700.0, "In a frame"), (72.0, 660.0, "After it")]);
    assert_eq!(
        markdown(&tagged(&content, &[&["TD"]])),
        "In a frame\n\nAfter it\n"
    );
}

#[test]
fn what_only_looks_like_a_table_is_none() {
    let is_text = |content: &str| {
        let blocks = decode(&pdf(&[content.to_owned()])).unwrap().blocks;
        let table = blocks.iter().find(|block| matches!(block, Block::Table(_)));
        assert_eq!(table, None);
    };
    // A numbered list, contents, two columns of text and two rows.
    let list: &[&[&str]] = &[
        &["1.", "Paint the wall"],
        &["2.", "Buy nails"],
        &["3.", "Rest"],
    ];
    is_text(&cells(700.0, 20.0, &[72.0, 90.0], list));
    let heading = at("F2", 11.0, 72.0, 640.0, "And");
    is_text(
        &(cells(700.0, 20.0, &[72.0, 90.0], list)
            + &heading
            + &cells(620.0, 20.0, &[72.0, 90.0], list)),
    );
    let contents: &[&[&str]] = &[
        &["Intro", "3"],
        &["Tools", "7"],
        &["Paint", "12"],
        &["End", "15"],
    ];
    is_text(&cells(700.0, 20.0, &[72.0, 300.0], contents));
    let column = [
        "The text of the first column",
        "goes on for a few lines and",
        "then to the next.",
    ];
    is_text(&(lines(72.0, 700.0, &column) + &lines(320.0, 700.0, &column)));
    is_text(&cells(
        700.0,
        20.0,
        &[72.0, 200.0],
        &[&["To:", "Ana"], &["From:", "Lu"]],
    ));
    // A frame around text, and the lines of a chart with the labels outside.
    is_text(&("70 600 300 120 re S\n".to_owned() + &lines(80.0, 700.0, &column)));
    let chart = "70 600 100 60 re 170 600 100 60 re 70 660 100 60 re S\n";
    is_text(&(chart.to_owned() + &lines(300.0, 700.0, &["One", "Two"])));
    // A drawing whose lines go through its labels.
    let labels = [
        (150.0, 700.0),
        (150.0, 630.0),
        (250.0, 700.0),
        (250.0, 630.0),
    ];
    let labels: String = labels
        .iter()
        .map(|&(x, y)| at("F1", 11.0, x, y, "A label"))
        .collect();
    let grid = "70 600 m 370 600 l 70 660 m 370 660 l 70 720 m 370 720 l \
        70 600 m 70 720 l 170 600 m 170 720 l 270 600 m 270 720 l 370 600 m 370 720 l S\n";
    is_text(&(grid.to_owned() + &labels));
    // Code with a number before each line.
    let code: &[&[&str]] = &[
        &["1", "read the file"],
        &["2", "if it is empty"],
        &["3", "stop"],
        &["4", "write the file"],
    ];
    is_text(&cells(700.0, 14.0, &[72.0, 95.0], code));
    // Lines spread out to fill the column, in a file that has gaps and no spaces.
    let spread = |y: f64, texts: &str| format!("BT /F1 11 Tf 72 {y} Td [{texts}] TJ ET\n");
    let words = "(These) -600 (words) -600 (are) -600 (far) -600 (apart)";
    let close = "(and) -280 (these) -280 (are) -280 (as) -280 (near) -280 (as) -280 (most)";
    let text: String = (0..6)
        .map(|n| {
            spread(
                700.0 - 13.0 * f64::from(n),
                if n < 3 { words } else { close },
            )
        })
        .collect();
    is_text(&text);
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

    // Cells that say that they cover all there is.
    let wide = "TD /A << /O /Table /ColSpan 2147483647 /RowSpan 2147483647 >>";
    let content = marked(&[(72.0, 700.0, "a"), (90.0, 700.0, "b")]);
    let row = [wide; 10];
    let rows: Vec<&[&str]> = vec![&row; 2000];
    let result = decode(&tagged(&content, &rows));
    assert!(
        matches!(result, Err(Error::LimitExceeded("data nodes"))),
        "{result:?}"
    );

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
    let rows: &[&[&str]] = &[&["a", "b"], &["c", "d"], &["e", "f"]];
    let table = "70 650 60 65 re 70 675 m 130 675 l 70 695 m 130 695 l 100 650 m 100 715 l S\n"
        .to_owned()
        + &cells(700.0, 20.0, &[72.0, 105.0], rows);
    let marks = marked(&[(72.0, 700.0, "a"), (90.0, 700.0, "b"), (72.0, 680.0, "c")]);
    let tags = tagged(&marks, &[&["TH /A << /RowSpan 2 >>", "TH"], &["TD"]]);
    for small in [pdf(&[text.clone(), text]), pdf(&[table]), tags] {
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
