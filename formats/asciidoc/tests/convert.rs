use primateria_core::{
    Align, Block, DecodeContext, Decoder, Document, Encoder, Error, Inline, Limits, Object, Span,
    Table,
};
use primateria_format_asciidoc::{AdocDecoder, AdocEncoder};

fn decode(input: &str) -> Result<Document, Error> {
    match AdocDecoder.decode(input.as_bytes(), &DecodeContext::new(&Limits::default()))? {
        Object::Document(document) => Ok(document),
        other => panic!("{other:?}"),
    }
}

fn encode(blocks: Vec<Block>) -> String {
    let object = Object::Document(Document { blocks });
    let bytes = AdocEncoder.encode(&object, &Default::default()).unwrap();
    String::from_utf8(bytes).unwrap()
}

fn text(text: &str) -> Inline {
    Inline::Text(text.to_owned())
}

fn paragraph(content: &str) -> Block {
    Block::Paragraph(vec![text(content)])
}

fn link(url: &str, title: &str, shown: &str) -> Inline {
    Inline::Link {
        url: url.to_owned(),
        title: title.to_owned(),
        content: vec![text(shown)],
    }
}

fn list(start: Option<u64>, tight: bool, items: Vec<Vec<Block>>) -> Block {
    Block::List {
        start,
        tight,
        items,
    }
}

/// The one paragraph `input` is.
fn inlines(input: &str) -> Vec<Inline> {
    match &decode(input).unwrap().blocks[..] {
        [Block::Paragraph(content)] => content.clone(),
        other => panic!("{other:?}"),
    }
}

fn cells(rows: &[&[&str]]) -> Vec<Vec<Vec<Inline>>> {
    let cell = |cell: &&str| match *cell {
        "" => Vec::new(),
        cell => vec![text(cell)],
    };
    rows.iter()
        .map(|row| row.iter().map(cell).collect())
        .collect()
}

#[test]
fn every_feature_reads_and_is_written_back() {
    let document = decode(include_str!("fixtures/adoc-features.adoc")).unwrap();
    let blocks = &document.blocks;
    let after = |title: &str| {
        let is =
            |b: &Block| matches!(b, Block::Heading { content, .. } if *content == [text(title)]);
        &blocks[blocks.iter().position(is).unwrap() + 1..]
    };
    assert_eq!(
        blocks[0],
        Block::Heading {
            level: 1,
            content: vec![text("Guia "), Inline::Strong(vec![text("rápido")])],
        }
    );
    let Block::Paragraph(links) = &after("Links")[0] else {
        panic!("{blocks:?}")
    };
    assert_eq!(
        links[0],
        link("https://example.com/repo", "", "The repository")
    );
    assert_eq!(links[2], link("docs/a%20b.html", "Tip", "a file"));
    assert_eq!(
        links[4],
        link("https://example.com/x_y", "", "https://example.com/x_y")
    );
    assert!(links.contains(&link("mailto:ana@example.com", "", "ana@example.com")));
    assert!(links.contains(&link("#tables", "", "the tables")));
    assert_eq!(
        links[links.len() - 2],
        Inline::Link {
            url: "https://example.com".into(),
            title: String::new(),
            content: vec![Inline::Image {
                url: "img/icon.png".into(),
                title: String::new(),
                alt: vec![text("An icon")],
                width: Some(16),
                height: None,
            }],
        }
    );
    let item = |text: &str| vec![paragraph(text)];
    let deep = list(None, true, vec![item("Deep")]);
    let nested = list(None, true, vec![vec![paragraph("One A"), deep]]);
    assert_eq!(
        after("Lists")[..4],
        [
            list(
                None,
                false,
                vec![
                    vec![paragraph("One"), nested],
                    vec![
                        Block::Paragraph(vec![text("Two"), Inline::SoftBreak, text("continued")]),
                        paragraph("A second paragraph."),
                        Block::Code {
                            info: "rust".into(),
                            text: "fn main() {} // <1>\n".into(),
                        },
                        list(Some(1), true, vec![item("The start")]),
                    ],
                ]
            ),
            list(
                Some(1),
                true,
                vec![
                    vec![paragraph("First"), list(Some(1), true, vec![item("Sub")])],
                    item("Second"),
                ]
            ),
            list(Some(4), true, vec![item("Four"), item("Five")]),
            list(
                None,
                false,
                vec![
                    vec![Block::Paragraph(vec![
                        Inline::Strong(vec![text("Term")]),
                        Inline::HardBreak,
                        text("What it means"),
                    ])],
                    vec![
                        Block::Paragraph(vec![Inline::Strong(vec![text("Other term")])]),
                        paragraph("Two"),
                        paragraph("blocks"),
                    ],
                ]
            ),
        ]
    );
    let tables = after("Tables");
    let mut table = Table::new(
        true,
        cells(&[
            &["Name", "Price"],
            &["Tea", "1 | 2"],
            &["Both", ""],
            &["Tall", "x"],
            &["", "y"],
        ]),
    );
    table.spans = vec![span(2, 0, 1, 2), span(3, 0, 2, 1)];
    assert_eq!(tables[1], Block::Table(table));
    // `ifdef` holds and `ifndef` does not.
    assert_eq!(tables[3..5], [paragraph("Shown."), Block::ThematicBreak]);
    assert_eq!(
        blocks[blocks.len() - 1],
        Block::Paragraph(vec![
            text("<u>raw</u> and \u{201c}curly\u{201d} & § "),
            Inline::Code("x_1 * y".into()),
        ])
    );
    assert_eq!(decode(&encode(blocks.clone())).unwrap(), document);
}

fn span(row: usize, column: usize, rows: usize, columns: usize) -> Span {
    Span {
        row,
        column,
        rows,
        columns,
    }
}

#[test]
fn tables_keep_alignment_and_merged_cells() {
    let mut table = Table::new(
        true,
        cells(&[
            &["a", "", "b", "c"],
            &["d", "e", "f", "g"],
            &["", "h", "", "i"],
            &["", "", "", ""],
            &["j", "", "", "k"],
        ]),
    );
    table.align = vec![Some(Align::Left), None, Some(Align::Center)];
    table.align.push(Some(Align::Right));
    table.spans = vec![
        span(0, 0, 1, 2),
        span(1, 0, 3, 1),
        span(2, 1, 1, 2),
        span(4, 0, 1, 3),
    ];
    let written = encode(vec![Block::Table(table.clone())]);
    assert_eq!(
        written,
        "[%header,cols=\"<,1,^,>\"]\n|===\n2+|a\n|b\n|c\n\n.3+|d\n|e\n|f\n|g\n\n\
        2+|h\n|i\n\n|\n|\n|\n\n3+|j\n|k\n|===\n"
    );
    assert_eq!(decode(&written).unwrap().blocks, [Block::Table(table)]);

    // One row that is all of a cell is no header, and one that has none is left out;
    // a cell of the header ends there.
    let mut table = Table::new(false, cells(&[&["a", ""], &["", ""], &["b"], &["c", "d"]]));
    table.spans = vec![span(0, 0, 2, 2)];
    let written = encode(vec![Block::Table(table.clone())]);
    let mut read = Table::new(false, cells(&[&["a", ""], &["b", ""], &["c", "d"]]));
    read.spans = vec![span(0, 0, 1, 2)];
    assert_eq!(decode(&written).unwrap().blocks, [Block::Table(read)]);
    table.header = true;
    let written = encode(vec![Block::Table(table.clone())]);
    table.spans = vec![span(0, 0, 1, 2)];
    table.rows[2].push(Vec::new());
    assert_eq!(decode(&written).unwrap().blocks, [Block::Table(table)]);

    // Entries for more than a column, with more than an alignment; and cells that go
    // on past the end of the table, or its last row.
    let read = decode("[cols=\"2*>.^2m,3a; ^ \"]\n|===\n|a |b |c .9+|d\n|e 2.4+|f\n|===");
    let mut table = Table::new(false, cells(&[&["a", "b", "c", "d"], &["e", "f", "", ""]]));
    table.align = vec![Some(Align::Right), Some(Align::Right), None];
    table.align.push(Some(Align::Center));
    table.spans = vec![span(0, 3, 2, 1), span(1, 1, 1, 2)];
    assert_eq!(read.unwrap().blocks, [Block::Table(table)]);
    let read = decode("[cols=3*]\n|===\n|a |b .2+|c\n|d\n|===");
    let mut table = Table::new(false, cells(&[&["a", "b", "c"], &["d", "", ""]]));
    table.spans = vec![span(0, 2, 2, 1)];
    assert_eq!(read.unwrap().blocks, [Block::Table(table)]);
}

#[test]
fn marks_open_and_close_as_in_asciidoctor() {
    let strong = |s: &str| Inline::Strong(vec![text(s)]);
    assert_eq!(
        inlines("a*b*c 2 * 3 * 4 *x*y"),
        [text("a*b*c 2 * 3 * 4 *x*y")]
    );
    assert_eq!(inlines("a**b**c"), [text("a"), strong("b"), text("c")]);
    assert_eq!(
        inlines("*a b*, [.big]*c*"),
        [strong("a b"), text(", "), strong("c")]
    );
    assert_eq!(inlines(r"\*a* \{b} \`c`"), [text("*a* {b} `c`")]);
    assert_eq!(inlines("`core`'s"), [text("`core`'s")]);
    assert_eq!(
        inlines("a (C) -- b ... it's {no}"),
        [text("a (C) -- b ... it's {no}")]
    );
    assert_eq!(inlines("((term)) (((a, b)))end"), [text("term end")]);
    assert_eq!(
        inlines("one +\ntwo"),
        [text("one"), Inline::HardBreak, text("two")]
    );
    assert_eq!(
        inlines("<https://a.b/c> (see http://d.e/f?g=1&h)."),
        [
            link("https://a.b/c", "", "https://a.b/c"),
            text(" (see "),
            link("http://d.e/f?g=1&h", "", "http://d.e/f?g=1&h"),
            text(")."),
        ]
    );
}

#[test]
fn a_link_in_a_link_and_marks_side_by_side() {
    let document = decode("link:a[b https://example.com[c\\] *d*]").unwrap();
    let Block::Paragraph(content) = &document.blocks[0] else {
        panic!("{document:?}");
    };
    let expected = Inline::Link {
        url: "a".into(),
        title: String::new(),
        content: vec![text("b c "), Inline::Strong(vec![text("d")])],
    };
    assert_eq!(content[..], [expected]);

    let bold = |shown| Inline::Strong(vec![text(shown)]);
    let blocks = vec![Block::Paragraph(vec![bold("a"), bold("b"), text(" c")])];
    let written = encode(blocks.clone());
    assert_eq!(written, "**a****b** c\n");
    assert_eq!(decode(&written).unwrap().blocks, blocks);
    // No-break spaces before a cell's `|` and as an indentation.
    assert!(decode("|===\n|a\u{a0}|b\n|===").is_ok());
    assert!(decode("  a\n\u{a0}b").is_ok());
    assert_eq!(decode("a [[[b]]").unwrap().blocks, [paragraph("a [")]);

    let table = |cell| {
        Block::Table(Table::new(
            false,
            vec![vec![vec![text(cell)]], vec![vec![text("b")]]],
        ))
    };
    let code = Block::Code {
        info: String::new(),
        text: "____\n--\n====\n".into(),
    };
    let item = vec![paragraph("a"), code.clone(), paragraph("b")];
    let blocks = vec![
        Block::Quote(vec![code]),
        list(None, false, vec![item]),
        Block::Paragraph(vec![text("1 +"), Inline::SoftBreak, text("2 +")]),
        Block::Paragraph(vec![Inline::Image {
            url: ":a".into(),
            title: "b".into(),
            alt: Vec::new(),
            width: None,
            height: None,
        }]),
        table("==="),
        Block::Paragraph(vec![link("a%20b", "", "a b")]),
    ];
    assert_eq!(decode(&encode(blocks.clone())).unwrap().blocks, blocks);
}

#[test]
fn images_keep_their_size() {
    let image = |alt: &str, title: &str, width, height| Inline::Image {
        url: "a.png".into(),
        title: title.into(),
        alt: match alt {
            "" => Vec::new(),
            alt => vec![text(alt)],
        },
        width,
        height,
    };
    let sizes = [
        (
            "image::a.png[b,120,80]",
            image("b", "", Some(120), Some(80)),
        ),
        ("image::a.png[b, 120]", image("b", "", Some(120), None)),
        ("image::a.png[,,80]", image("", "", None, Some(80))),
        (
            "image::a.png[b,50%,height=1in]",
            image("b", "", None, Some(96)),
        ),
        (
            "image::a.png[width=\"120\"]",
            image("", "", Some(120), None),
        ),
    ];
    for (source, image) in sizes {
        let blocks = [Block::Paragraph(vec![image])];
        assert_eq!(decode(source).unwrap().blocks, blocks, "{source}");
        assert_eq!(decode(&encode(blocks.to_vec())).unwrap().blocks, blocks);
    }
    let line = Block::Paragraph(vec![
        text("x "),
        image("b, c", "d", Some(120), Some(80)),
        text(" y"),
    ]);
    let written = encode(vec![line.clone()]);
    assert!(
        written.contains(",width=120,height=80,title=\"d\"]"),
        "{written}"
    );
    assert_eq!(decode(&written).unwrap().blocks, [line]);
}

#[test]
fn text_that_looks_like_marks_is_written_as_text() {
    let lines = [
        "* no list",
        "- no",
        ". no",
        "1. no",
        "a. no",
        "iv) no",
        "= no",
        "# no",
        "== no",
        "----",
        "|===",
        "[no]",
        ".No",
        ":no: x",
        "// no",
        "+",
        "'''",
        "<<<",
        "NOTE: no",
        "image::no[]",
        "include::no[]",
        "no:: x",
        "no::",
        "a;; b",
        "*a* _b_ `c` #d# ^e^ ~f~",
        "**a**b__c__",
        "C++ and D++",
        "+a+ {empty} \\*a*",
        "[[a]] ((b)) <<c>> <1>",
        "https://no.no no@no.no",
        "link:no[a] a:b[c] pass:[a]",
        "&amp; &#65; AT&T; a&b",
        "`` a ` b",
        "a|b",
        "$$a$$",
        "[x]",
        "~~~~",
        "x^2^ ~/a ~/b",
        "\"a\" 'b'",
        "#1 and C#",
        "a*; b",
        "\u{a0}a\u{a0}",
    ];
    for line in lines {
        let blocks = [
            paragraph(line),
            Block::Paragraph(vec![text("a"), Inline::SoftBreak, text(line)]),
            Block::Paragraph(vec![text(line), Inline::Code("x".into()), text(line)]),
            Block::Paragraph(vec![Inline::Code(line.into())]),
            Block::Paragraph(vec![text("a"), Inline::Strong(vec![text(line)]), text("b")]),
            Block::Paragraph(vec![link("https://a.b/_c_#d", line, line), text(line)]),
            Block::Heading {
                level: 2,
                content: vec![text(line)],
            },
            list(
                Some(1),
                true,
                vec![vec![paragraph(line)], vec![paragraph(line)]],
            ),
            Block::Table(Table::new(false, vec![vec![vec![text(line)]]; 2])),
        ];
        for block in blocks {
            let written = encode(vec![block.clone(), paragraph("z")]);
            let read = decode(&written).unwrap().blocks;
            assert_eq!(read, [block, paragraph("z")], "{written}");
        }
    }
}

#[test]
fn blocks_are_written_so_that_they_stay_apart() {
    let item = |text: &str| vec![paragraph(text)];
    let bullets = |text: &str| list(None, true, vec![item(text)]);
    let code = |text: &str| Block::Code {
        info: "r, \"x\"".into(),
        text: text.into(),
    };
    let blocks = vec![
        bullets("a"),
        list(Some(1), true, vec![item("b"), vec![]]),
        list(
            None,
            false,
            vec![vec![
                code("----\n-----\ninclude::x[]\n"),
                bullets("c"),
                bullets("d"),
                Block::Quote(vec![
                    Block::Heading {
                        level: 1,
                        content: vec![text("e")],
                    },
                    Block::Quote(vec![bullets("f"), bullets("g")]),
                ]),
                paragraph("h"),
            ]],
        ),
        paragraph("i"),
        Block::Table(Table::new(true, cells(&[&["j"], &["k"]]))),
        Block::Table(Table::new(false, cells(&[&["l"], &["m"]]))),
    ];
    let written = encode(blocks.clone());
    assert_eq!(decode(&written).unwrap().blocks, blocks, "{written}");
}

#[test]
fn what_needs_another_file_or_never_ends_is_an_error() {
    for (input, error) in [
        ("include::a.adoc[]", "adoc: include"),
        ("ifeval::[1 < 2]\nendif::[]", "adoc: ifeval"),
        ("[format=csv]\n|===\na,b\n|===", "adoc: CSV table"),
        (",===\na,b\n,===", "adoc: CSV table"),
    ] {
        let found = decode(input);
        assert!(
            matches!(found, Err(Error::UnsupportedFeature(e)) if e == error),
            "{found:?}"
        );
    }
    let many = format!(
        ":a: {}\n:b: {}\n\n{}",
        "x".repeat(999),
        "{a}".repeat(999),
        "{b}".repeat(99)
    );
    let deep: String = (4..200).map(|len| "=".repeat(len) + "\n").collect();
    for input in [&*many, "|===\n999999*|a\n|===", &deep] {
        assert!(matches!(decode(input), Err(Error::LimitExceeded(_))));
    }
    assert!(matches!(
        AdocDecoder.decode(b"\xff", &DecodeContext::new(&Limits::default())),
        Err(Error::Corrupt("adoc: invalid UTF-8"))
    ));
}
