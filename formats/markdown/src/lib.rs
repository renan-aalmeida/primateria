#![deny(unsafe_code)]
//! Primateria Markdown format crate: decode CommonMark 0.31.2
//! (<https://spec.commonmark.org/0.31.2/>), with GitHub's tables, into a
//! `Document`.
//!
//! The parser follows the reference implementation commonmark.js. Raw HTML
//! is not recognized: `<div>` stays text, so an encoder escapes it instead of
//! passing it through. Input is UTF-8 (a BOM is skipped); invalid UTF-8 is
//! `Corrupt`. Block and inline nesting deeper than the data depth limit is
//! `LimitExceeded("data depth")`. Encoding (`MarkdownEncoder`) writes
//! CommonMark that decodes back to the same document.

mod blocks;
mod encoder;
mod inlines;

use primateria_core::{Confidence, DecodeContext, Decoder, Error, Object, Probe, Result};

pub use encoder::MarkdownEncoder;

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// How much of the input the probe looks at.
const HEAD: usize = 1024;

#[derive(Debug, Default, Clone, Copy)]
pub struct MarkdownDecoder;

impl Decoder for MarkdownDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let input = input.strip_prefix(BOM).unwrap_or(input);
        let text =
            std::str::from_utf8(input).map_err(|_| Error::Corrupt("markdown: invalid UTF-8"))?;
        Ok(Object::Document(blocks::parse(text, limits)?))
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct MarkdownProbe;

impl Probe for MarkdownProbe {
    /// `Weak` for non-empty UTF-8 text with no NUL byte in the first 1024
    /// bytes, `No` otherwise. Markdown has no magic: any text is Markdown, so
    /// this decides only when the file name says `.md` or no other probe
    /// claims the input.
    fn probe(&self, input: &[u8]) -> Confidence {
        let head = &input[..input.len().min(HEAD)];
        if head.is_empty() || head.contains(&0) {
            return Confidence::No;
        }
        match std::str::from_utf8(head) {
            Ok(_) => Confidence::Weak,
            // A character cut by the end of the head is fine; a bad byte is not.
            Err(err) if err.error_len().is_none() && head.len() < input.len() => Confidence::Weak,
            Err(_) => Confidence::No,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use primateria_core::{Align, Block, Document, Encoder, Inline, Limits, Table};

    fn decode(input: &str) -> Document {
        match MarkdownDecoder.decode(input.as_bytes(), &DecodeContext::new(&Limits::default())) {
            Ok(Object::Document(document)) => document,
            other => panic!("{other:?}"),
        }
    }

    fn text(s: &str) -> Inline {
        Inline::Text(s.into())
    }

    fn encode(blocks: Vec<Block>) -> String {
        let object = Object::Document(Document { blocks });
        let bytes = MarkdownEncoder
            .encode(&object, &Default::default())
            .unwrap();
        String::from_utf8(bytes).unwrap()
    }

    fn cells(rows: &[&[&str]]) -> Vec<Vec<Vec<Inline>>> {
        rows.iter()
            .map(|row| {
                row.iter()
                    .map(|cell| {
                        if cell.is_empty() {
                            vec![]
                        } else {
                            vec![text(cell)]
                        }
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn github_tables() {
        // GitHub's examples: no outer pipes, escaped pipes, short and long
        // rows, a table ended by a quote, a paragraph line before the header.
        let document =
            decode("Intro\n| a | b |\n|:-|-:|\n| `x\\|y` | **z** |\nc\n| d | e | f |\n> q\n");
        let mut table = Table::new(
            true,
            vec![
                vec![vec![text("a")], vec![text("b")]],
                vec![
                    vec![Inline::Code("x|y".into())],
                    vec![Inline::Strong(vec![text("z")])],
                ],
                vec![vec![text("c")]],
                vec![vec![text("d")], vec![text("e")]],
            ],
        );
        table.align = vec![Some(Align::Left), Some(Align::Right)];
        assert_eq!(
            document.blocks,
            vec![
                Block::Paragraph(vec![text("Intro")]),
                Block::Table(table),
                Block::Quote(vec![Block::Paragraph(vec![text("q")])]),
            ]
        );
        // Cell counts differ: no table. `---` alone stays a setext heading.
        assert!(matches!(
            decode("a | b\n| - |\n").blocks[..],
            [Block::Paragraph(_)]
        ));
        assert!(matches!(
            decode("a\n---\n").blocks[..],
            [Block::Heading { level: 2, .. }]
        ));
    }

    #[test]
    fn tables_round_trip_through_the_encoder() {
        let blocks = vec![
            Block::Table(Table::new(true, cells(&[&["Nome", "a|b"], &["Ana", ""]]))),
            Block::Table(Table::new(false, cells(&[&["1", "2"]]))),
            // A paragraph that looks like a delimiter row stays a paragraph.
            Block::Paragraph(vec![
                text("x | y"),
                Inline::SoftBreak,
                text("| --- | --- |"),
            ]),
        ];
        let written = encode(blocks.clone());
        assert_eq!(
            written,
            "| Nome | a\\|b |\n| --- | --- |\n| Ana |  |\n\n|  |  |\n| --- | --- |\n| 1 | 2 |\n\nx | y\n\\| --- | --- |\n"
        );
        assert_eq!(decode(&written).blocks, blocks);
        let mut aligned = Table::new(false, cells(&[&["1", "2", "3"], &["4", "5", "6", "7"]]));
        aligned.align = vec![Some(Align::Center), None, Some(Align::Right)];
        let written = encode(vec![Block::Table(aligned.clone())]);
        let delimiters = "\n| :-: | --- | --: | --- |\n";
        assert!(written.contains(delimiters), "{written}");
        assert_eq!(decode(&written).blocks, [Block::Table(aligned)]);
        // A cell's line break becomes a space: a row is one line.
        let broken = vec![Block::Table(Table::new(
            true,
            vec![vec![vec![text("a"), Inline::HardBreak, text("b")]]],
        ))];
        assert_eq!(encode(broken), "| a b |\n| --- |\n");
    }

    #[test]
    fn headings_lists_quotes_and_code() {
        let document = decode("# Title\n\n- a\n- b\n\n> quoted\n\n```rust\nfn x() {}\n```\n");
        assert_eq!(
            document.blocks,
            vec![
                Block::Heading {
                    level: 1,
                    content: vec![text("Title")],
                },
                Block::List {
                    start: None,
                    tight: true,
                    items: vec![
                        vec![Block::Paragraph(vec![text("a")])],
                        vec![Block::Paragraph(vec![text("b")])],
                    ],
                },
                Block::Quote(vec![Block::Paragraph(vec![text("quoted")])]),
                Block::Code {
                    info: "rust".into(),
                    text: "fn x() {}\n".into(),
                },
            ]
        );
    }

    #[test]
    fn reference_defined_after_its_use() {
        let document = decode("[docs]\n\n[docs]: https://example.com\n");
        assert_eq!(
            document.blocks,
            vec![Block::Paragraph(vec![Inline::Link {
                url: "https://example.com".into(),
                title: String::new(),
                content: vec![text("docs")],
            }])]
        );
    }

    #[test]
    fn bom_crlf_and_empty_input() {
        assert_eq!(decode("\u{FEFF}a\r\nb").blocks.len(), 1);
        assert!(decode("").blocks.is_empty());
    }

    #[test]
    fn invalid_utf8_is_corrupt() {
        let err = MarkdownDecoder
            .decode(b"a\xFFb", &DecodeContext::new(&Limits::default()))
            .unwrap_err();
        assert!(matches!(err, Error::Corrupt("markdown: invalid UTF-8")));
    }

    #[test]
    fn deep_quotes_hit_the_depth_limit_without_recursing() {
        let limits = Limits::default();
        let deep = ">".repeat(100_000);
        let ctx = DecodeContext::new(&limits);
        let err = MarkdownDecoder.decode(deep.as_bytes(), &ctx).unwrap_err();
        assert!(matches!(err, Error::LimitExceeded("data depth")));
    }

    #[test]
    fn probe_claims_text_weakly() {
        assert_eq!(MarkdownProbe.probe(b"# hi"), Confidence::Weak);
        assert_eq!(MarkdownProbe.probe(b""), Confidence::No);
        assert_eq!(MarkdownProbe.probe(b"a\0b"), Confidence::No);
        assert_eq!(MarkdownProbe.probe(b"\xFF\xFE"), Confidence::No);
    }
}
