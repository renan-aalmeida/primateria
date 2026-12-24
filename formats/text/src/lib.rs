#![deny(unsafe_code)]
//! Primateria plain text format crate: `.txt` as a `Document`.
//!
//! Decoding splits the text into paragraphs at blank lines; the lines of a
//! paragraph are joined by hard breaks, so each line stays a line, as
//! LibreOffice and browsers show a `.txt`. Nothing in them is markup, so
//! `*a*` stays `*a*`. Input is UTF-8, UTF-16 with a byte order mark, or else
//! Windows-1252, the "ANSI" of Notepad and other Windows tools.
//!
//! Encoding lays a document out as readable text. All the words and every
//! URL are kept; the formatting becomes layout: a level 1 or 2 heading is
//! underlined with `=` or `-`, a quote is prefixed with `> `, list items with
//! `- ` or their number, code is indented by four spaces, a thematic break is
//! `* * *`, a table row is a line with its cells split by ` | ` (a header row
//! underlined with `---` per cell, line breaks in a cell as spaces), and a link or image keeps its address after its text as
//! `text <url>`, but for a picture held in the document itself. Emphasis, strong and code spans lose their markers.

use primateria_core::text::{
    decode_text_head, decode_text_or_windows_1252, windows_1252_text, InvalidText,
};
use primateria_core::{
    Block, Confidence, DecodeContext, Decoder, Document, EncodeOptions, Encoder, Error, Inline,
    Object, Probe, Result, Table,
};

/// How much of the input the probe looks at.
const HEAD: usize = 1024;

/// Decodes text into paragraphs. CRLF and CR end lines too; trailing
/// whitespace on a line is dropped, leading whitespace kept.
///
/// Errors: `check_input_len`; `Corrupt("text: invalid UTF-8")` for UTF-8 that
/// breaks after an accented character, or `Corrupt("text: invalid UTF-16")`.
#[derive(Debug, Default, Clone, Copy)]
pub struct TextDecoder;

impl Decoder for TextDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        ctx.limits().check_input_len(input.len())?;
        let text = decode_text_or_windows_1252(input).map_err(|bad| {
            Error::Corrupt(match bad {
                InvalidText::Utf8 => "text: invalid UTF-8",
                InvalidText::Utf16 => "text: invalid UTF-16",
            })
        })?;
        let mut blocks = Vec::new();
        let mut paragraph: Vec<Inline> = Vec::new();
        // `lines` ends lines at LF and CRLF; a CR left over is an old Mac line end.
        for line in text.lines().flat_map(|line| line.split('\r')) {
            let line = line.trim_end();
            if line.is_empty() {
                if !paragraph.is_empty() {
                    blocks.push(Block::Paragraph(std::mem::take(&mut paragraph)));
                }
                continue;
            }
            if !paragraph.is_empty() {
                paragraph.push(Inline::HardBreak);
            }
            paragraph.push(Inline::Text(line.to_owned()));
        }
        if !paragraph.is_empty() {
            blocks.push(Block::Paragraph(paragraph));
        }
        Ok(Object::Document(Document { blocks }))
    }
}

/// Detects text as a last resort, like Markdown's probe.
#[derive(Debug, Default, Clone, Copy)]
pub struct TextProbe;

impl Probe for TextProbe {
    /// `Weak` for non-empty UTF-8 text, or UTF-16 with a BOM, with no NUL in
    /// the first 1024 bytes, or for Windows-1252 text with no control byte
    /// but tab, CR, LF and form feed; `No` otherwise. Registered after Markdown, so it
    /// decides only when the name says `.txt`.
    fn probe(&self, input: &[u8]) -> Confidence {
        match decode_text_head(input, HEAD) {
            Some(head) if !head.is_empty() && !head.contains('\0') => Confidence::Weak,
            None if windows_1252_text(&input[..input.len().min(HEAD)]).is_some() => {
                Confidence::Weak
            }
            _ => Confidence::No,
        }
    }
}

/// Lays a `Document` out as plain text, ending with one newline; an empty
/// document is empty output.
///
/// Errors: `ClassMismatch` for a non-document object;
/// `UnsupportedFeature("text: unknown block")` or `("text: unknown inline")`
/// for a node kind added later.
#[derive(Debug, Default, Clone, Copy)]
pub struct TextEncoder;

impl Encoder for TextEncoder {
    fn encode(&self, obj: &Object<'_>, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let lines = blocks(&obj.document()?.blocks, false)?;
        let mut out = lines.join("\n");
        if !out.is_empty() {
            out.push('\n');
        }
        Ok(out.into_bytes())
    }
}

/// The lines of `blocks`, a blank line between two blocks unless `tight`.
fn blocks(blocks: &[Block], tight: bool) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    for (at, block) in blocks.iter().enumerate() {
        if at > 0 && !tight {
            lines.push(String::new());
        }
        lines.extend(block_lines(block)?);
    }
    Ok(lines)
}

fn block_lines(block: &Block) -> Result<Vec<String>> {
    Ok(match block {
        Block::Paragraph(content) => inlines(content)?.split('\n').map(String::from).collect(),
        Block::Heading { level, content } => {
            let text = inlines(content)?.replace('\n', " ");
            let rule = match level {
                1 => Some('='),
                2 => Some('-'),
                _ => None,
            };
            let mut lines = vec![text];
            if let Some(rule) = rule {
                let width = lines[0].chars().count().max(3);
                lines.push(rule.to_string().repeat(width));
            }
            lines
        }
        Block::ThematicBreak => vec!["* * *".to_owned()],
        Block::Table(Table { header, rows, .. }) => {
            let rows = rows
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|cell| Ok(inlines(cell)?.replace('\n', " ")))
                        .collect::<Result<Vec<_>>>()
                })
                .collect::<Result<Vec<_>>>()?;
            // Not lined up in columns: padding a wide column down many rows
            // would grow the output quadratically.
            let mut lines = Vec::new();
            for (at, row) in rows.iter().enumerate() {
                lines.push(row.join(" | ").trim_end().to_owned());
                if at == 0 && *header {
                    lines.push(vec!["---"; row.len()].join(" | "));
                }
            }
            lines
        }
        Block::Quote(inner) => blocks(inner, false)?
            .into_iter()
            .map(|line| {
                if line.is_empty() {
                    ">".to_owned()
                } else {
                    format!("> {line}")
                }
            })
            .collect(),
        Block::List {
            start,
            tight,
            items,
        } => {
            let mut lines = Vec::new();
            for (n, item) in items.iter().enumerate() {
                if n > 0 && !tight {
                    lines.push(String::new());
                }
                let marker = match start {
                    Some(first) => format!("{}. ", first.saturating_add(n as u64)),
                    None => "- ".to_owned(),
                };
                let indent = " ".repeat(marker.chars().count());
                for (at, line) in blocks(item, *tight)?.into_iter().enumerate() {
                    lines.push(match (at, line.is_empty()) {
                        (0, _) => format!("{marker}{line}"),
                        (_, true) => line,
                        _ => format!("{indent}{line}"),
                    });
                }
                if item.is_empty() {
                    lines.push(marker.trim_end().to_owned());
                }
            }
            lines
        }
        Block::Code { text, .. } => text
            .lines()
            .map(|line| {
                if line.is_empty() {
                    String::new()
                } else {
                    format!("    {line}")
                }
            })
            .collect(),
        _ => return Err(Error::UnsupportedFeature("text: unknown block")),
    })
}

/// The text of `content`, a newline for each line break.
fn inlines(content: &[Inline]) -> Result<String> {
    let mut out = String::new();
    for inline in content {
        match inline {
            Inline::Text(text) | Inline::Code(text) => out.push_str(text),
            Inline::Emphasis(inner) | Inline::Strong(inner) => out.push_str(&inlines(inner)?),
            Inline::Link { url, content, .. } => with_url(&mut out, &inlines(content)?, url),
            // A picture itself, not where one is.
            Inline::Image { url, alt, .. } if url.starts_with("data:") => {
                out.push_str(&inlines(alt)?);
            }
            Inline::Image { url, alt, .. } => with_url(&mut out, &inlines(alt)?, url),
            Inline::SoftBreak | Inline::HardBreak => out.push('\n'),
            _ => return Err(Error::UnsupportedFeature("text: unknown inline")),
        }
    }
    Ok(out)
}

/// `text <url>`, or the one of them that says it all.
fn with_url(out: &mut String, text: &str, url: &str) {
    let bare = url.strip_prefix("mailto:").unwrap_or(url);
    if url.is_empty() || text == url || text == bare {
        out.push_str(text);
    } else if text.is_empty() {
        out.push_str(&format!("<{url}>"));
    } else {
        out.push_str(&format!("{text} <{url}>"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use primateria_core::Limits;

    fn decode(input: &[u8]) -> Document {
        let object = TextDecoder
            .decode(input, &DecodeContext::new(&Limits::default()))
            .unwrap();
        object.as_document().unwrap().clone()
    }

    fn encode(blocks: Vec<Block>) -> String {
        let object = Object::Document(Document { blocks });
        String::from_utf8(
            TextEncoder
                .encode(&object, &EncodeOptions::default())
                .unwrap(),
        )
        .unwrap()
    }

    fn text(s: &str) -> Inline {
        Inline::Text(s.into())
    }

    #[test]
    fn paragraphs_split_at_blank_lines_and_markup_stays_text() {
        let document = decode(b"Dear *Ana*,\r\n  indented  \r\n\r\n \t\nBye.\rSee you\n");
        assert_eq!(
            document.blocks,
            vec![
                Block::Paragraph(vec![
                    text("Dear *Ana*,"),
                    Inline::HardBreak,
                    text("  indented")
                ]),
                Block::Paragraph(vec![text("Bye."), Inline::HardBreak, text("See you")]),
            ]
        );
        assert!(decode(b"").blocks.is_empty());
        assert!(decode(b"\n \n").blocks.is_empty());
    }

    #[test]
    fn text_round_trips_once_normalized() {
        let input = "First line\nsecond line\n\n  Indented paragraph\n\nLast\n";
        assert_eq!(encode(decode(input.as_bytes()).blocks), input);
        let utf16: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("Olá\n".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(encode(decode(&utf16).blocks), "Olá\n");
    }

    #[test]
    fn tables_are_one_line_per_row() {
        let cell = |s: &str| vec![text(s)];
        let table = Block::Table(Table::new(
            true,
            vec![
                vec![cell("Nome"), cell("Cidade")],
                vec![
                    cell("Ana"),
                    vec![text("São"), Inline::HardBreak, text("Paulo")],
                ],
                vec![cell("Bruno"), vec![]],
            ],
        ));
        assert_eq!(
            encode(vec![table]),
            "Nome | Cidade\n--- | ---\nAna | São Paulo\nBruno |\n"
        );
    }

    #[test]
    fn notepad_ansi_reads_as_windows_1252() {
        let ansi = b"Caf\xE9 \x93quente\x94\r\nR\xE1pido\r\n";
        assert_eq!(TextProbe.probe(ansi), Confidence::Weak);
        assert_eq!(encode(decode(ansi).blocks), "Café “quente”\nRápido\n");
        assert_eq!(TextProbe.probe(b"\xFF\xD8\xFF\x01\x02"), Confidence::No);
    }

    #[test]
    fn layout_keeps_every_word_and_url() {
        let out = encode(vec![
            Block::Heading {
                level: 1,
                content: vec![text("Título")],
            },
            Block::Paragraph(vec![
                Inline::Strong(vec![text("Read")]),
                text(" the "),
                Inline::Link {
                    url: "https://x.org".into(),
                    title: String::new(),
                    content: vec![Inline::Emphasis(vec![text("docs")])],
                },
                text(", mail "),
                Inline::Link {
                    url: "mailto:a@b.c".into(),
                    title: String::new(),
                    content: vec![text("a@b.c")],
                },
                Inline::HardBreak,
                Inline::Code("x = 1".into()),
            ]),
            Block::Heading {
                level: 3,
                content: vec![text("Steps")],
            },
            Block::List {
                start: Some(9),
                tight: true,
                items: vec![
                    vec![Block::Paragraph(vec![text("nine")])],
                    vec![
                        Block::Paragraph(vec![text("ten")]),
                        Block::List {
                            start: None,
                            tight: true,
                            items: vec![vec![Block::Paragraph(vec![text("sub")])]],
                        },
                    ],
                ],
            },
            Block::Quote(vec![
                Block::Paragraph(vec![text("q1")]),
                Block::Paragraph(vec![text("q2")]),
            ]),
            Block::Code {
                info: "rust".into(),
                text: "fn main() {}\n\n// end\n".into(),
            },
            Block::ThematicBreak,
            Block::Paragraph(vec![Inline::Image {
                url: "cat.png".into(),
                title: String::new(),
                alt: vec![text("a cat")],
                width: None,
                height: None,
            }]),
        ]);
        assert_eq!(
            out,
            "Título\n======\n\nRead the docs <https://x.org>, mail a@b.c\nx = 1\n\nSteps\n\n\
             9. nine\n10. ten\n    - sub\n\n> q1\n>\n> q2\n\n    fn main() {}\n\n    // end\n\n\
             * * *\n\na cat <cat.png>\n"
        );
    }

    #[test]
    fn probe_takes_text_and_leaves_binary() {
        assert_eq!(TextProbe.probe(b"hello"), Confidence::Weak);
        assert_eq!(TextProbe.probe(b""), Confidence::No);
        assert_eq!(TextProbe.probe(b"a\0b"), Confidence::No);
        // Not UTF-8 is Windows-1252 text, unless a control byte says binary.
        assert_eq!(TextProbe.probe(&[0xC3, 0x28]), Confidence::Weak);
        assert_eq!(TextProbe.probe(&[0xC3, 0x28, 0x01]), Confidence::No);
    }
}
