//! Markdown encoder: a `Document` as CommonMark that the decoder reads back
//! to the same document. Text is escaped where CommonMark would read it as
//! markup; formatting uses `*`, `**`, ATX headings, `-`/`1.` lists, `>`
//! quotes, fenced code and GitHub's pipe tables.

use primateria_core::{Align, Block, EncodeOptions, Encoder, Error, Inline, Object, Result};

use crate::blocks::delimiter_row;

/// Writes a `Document` as CommonMark, ending with one newline; an empty
/// document is empty output.
///
/// Text escapes `\` `` ` `` `*` `_` `[` `]` `<` and an `&` that starts an
/// entity; at a line start also `#` `>` `+` `-` `=` `~`, the `.`/`)` after a
/// number, and a leading space or tab (as `&#32;`/`&#9;`). Lists next to
/// each other alternate `-`/`*` and `.`/`)` so they stay apart. A heading's
/// line breaks become spaces, and an empty code span `` ` ` ``: CommonMark
/// has no way to write those. A table is a pipe table whose header row is as
/// wide as its widest row; a table without a header gets an empty one, which
/// the decoder drops again. Short rows stay short, columns keep their
/// alignment, and what a merged cell covers is empty cells.
/// A cell's `|` is escaped and its line breaks become spaces, since a row is
/// one line. A paragraph line that would read as a table's delimiter row is
/// escaped.
///
/// Errors: `ClassMismatch` for a non-document object;
/// `UnsupportedFeature("markdown: unknown block")` or `("markdown: unknown
/// inline")` for a node kind added later.
#[derive(Debug, Default, Clone, Copy)]
pub struct MarkdownEncoder;

impl Encoder for MarkdownEncoder {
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
    let mut previous_list: Option<(bool, bool)> = None;
    for (at, block) in blocks.iter().enumerate() {
        if at > 0 && !tight {
            lines.push(String::new());
        }
        let alternate = match (block, previous_list) {
            (Block::List { start, .. }, Some((ordered, alt))) if start.is_some() == ordered => !alt,
            _ => false,
        };
        previous_list = match block {
            Block::List { start, .. } => Some((start.is_some(), alternate)),
            _ => None,
        };
        lines.extend(block_lines(block, alternate)?);
    }
    Ok(lines)
}

fn block_lines(block: &Block, alternate: bool) -> Result<Vec<String>> {
    Ok(match block {
        Block::Paragraph(content) => paragraph(content)?,
        // A level 1–2 heading with line breaks keeps them as a setext heading.
        Block::Heading { level, content } if *level <= 2 && paragraph(content)?.len() > 1 => {
            let mut lines = paragraph(content)?;
            lines.push(if *level == 1 { "===" } else { "---" }.to_owned());
            lines
        }
        Block::Heading { level, content } => {
            let mut text = paragraph(content)?.join(" ");
            // A closing run of `#` would be eaten as the closing sequence.
            if text.ends_with('#') {
                text.insert(text.len() - 1, '\\');
            }
            let hashes = "#".repeat(usize::from((*level).clamp(1, 6)));
            vec![if text.is_empty() {
                hashes
            } else {
                format!("{hashes} {}", text.trim_start_matches("&#32;"))
            }]
        }
        Block::ThematicBreak => vec!["* * *".to_owned()],
        Block::Quote(inner) if inner.is_empty() => vec![">".to_owned()],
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
                let marker = match (start, alternate) {
                    (Some(first), false) => format!("{}. ", first.saturating_add(n as u64)),
                    (Some(first), true) => format!("{}) ", first.saturating_add(n as u64)),
                    (None, false) => "- ".to_owned(),
                    (None, true) => "* ".to_owned(),
                };
                let indent = " ".repeat(marker.len());
                let body = blocks(item, *tight)?;
                if body.is_empty() {
                    lines.push(marker.trim_end().to_owned());
                }
                for (at, line) in body.into_iter().enumerate() {
                    lines.push(match (at, line.is_empty()) {
                        (0, _) => format!("{marker}{line}"),
                        (_, true) => line,
                        _ => format!("{indent}{line}"),
                    });
                }
            }
            lines
        }
        Block::Code { info, text } => {
            let fence_char = if info.contains('`') { '~' } else { '`' };
            let longest = longest_run(text, fence_char);
            let fence = fence_char.to_string().repeat(longest.max(2) + 1);
            let mut lines = vec![format!("{fence}{info}")];
            lines.extend(text.lines().map(String::from));
            lines.push(fence);
            lines
        }
        Block::Table(table) => {
            let columns = table.columns();
            if columns == 0 {
                return Ok(Vec::new());
            }
            let mut rows = table.rows.iter();
            let first = if table.header { rows.next() } else { None };
            let mut delimiters = String::from("|");
            for column in 0..columns {
                delimiters.push_str(match table.align.get(column).copied().flatten() {
                    Some(Align::Left) => " :-- |",
                    Some(Align::Center) => " :-: |",
                    Some(Align::Right) => " --: |",
                    _ => " --- |",
                });
            }
            let mut lines = vec![
                table_row(first.map_or(&[][..], Vec::as_slice), columns)?,
                delimiters,
            ];
            for row in rows {
                lines.push(table_row(row, row.len())?);
            }
            lines
        }
        _ => return Err(Error::UnsupportedFeature("markdown: unknown block")),
    })
}

/// One table row as `| a | b |`, padded with empty cells to `columns`.
fn table_row(row: &[Vec<Inline>], columns: usize) -> Result<String> {
    let mut line = String::from("|");
    for at in 0..columns {
        let mut cell = String::new();
        inlines(row.get(at).map_or(&[][..], Vec::as_slice), &mut cell)?;
        let cell = cell
            .replace("\\\n", " ")
            .replace('\n', " ")
            .replace('|', "\\|");
        line.push(' ');
        line.push_str(cell.trim());
        line.push_str(" |");
    }
    Ok(line)
}

/// The longest run of `c` in `text`.
fn longest_run(text: &str, c: char) -> usize {
    text.split(|ch| ch != c).map(str::len).max().unwrap_or(0)
}

/// A paragraph's lines, with line-start escapes applied.
fn paragraph(content: &[Inline]) -> Result<Vec<String>> {
    let mut text = String::new();
    inlines(content, &mut text)?;
    Ok(text.split('\n').map(escape_line_start).collect())
}

fn escape_line_start(line: &str) -> String {
    if delimiter_row(line).is_some() {
        return format!("\\{line}");
    }
    let mut chars = line.chars();
    match chars.next() {
        Some(' ') => return format!("&#32;{}", chars.as_str()),
        Some('\t') => return format!("&#9;{}", chars.as_str()),
        Some('#' | '>' | '+' | '-' | '=' | '~') => return format!("\\{line}"),
        _ => {}
    }
    // `1.` or `1)` would start an ordered list.
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits) && matches!(line.as_bytes().get(digits), Some(b'.' | b')')) {
        return format!("{}\\{}", &line[..digits], &line[digits..]);
    }
    line.to_owned()
}

fn inlines(content: &[Inline], out: &mut String) -> Result<()> {
    for inline in content {
        match inline {
            Inline::Text(text) => escape_text(text, out),
            Inline::Code(code) => code_span(code, out),
            // `**a**` would read as strong and `***a***` as emphasis around
            // strong: an emphasis at either edge switches to underscores.
            Inline::Emphasis(inner) => {
                let mark = if edge_emphasis(inner) { "_" } else { "*" };
                out.push_str(mark);
                inlines(inner, out)?;
                out.push_str(mark);
            }
            Inline::Strong(inner) => {
                let mark = if edge_emphasis(inner) { "__" } else { "**" };
                out.push_str(mark);
                inlines(inner, out)?;
                out.push_str(mark);
            }
            Inline::Link {
                url,
                title,
                content,
            } => {
                if title.is_empty() && is_autolink(url, content) {
                    out.push('<');
                    out.push_str(url.strip_prefix("mailto:").unwrap_or(url));
                    out.push('>');
                } else {
                    // `!` right before `[` would make the link an image.
                    if out.ends_with('!') && !out.ends_with("\\!") {
                        out.insert(out.len() - 1, '\\');
                    }
                    out.push('[');
                    inlines(content, out)?;
                    out.push(']');
                    destination(url, title, out);
                }
            }
            Inline::Image {
                url, title, alt, ..
            } => {
                out.push_str("![");
                inlines(alt, out)?;
                out.push(']');
                destination(url, title, out);
            }
            Inline::SoftBreak => out.push('\n'),
            Inline::HardBreak => out.push_str("\\\n"),
            _ => return Err(Error::UnsupportedFeature("markdown: unknown inline")),
        }
    }
    Ok(())
}

fn edge_emphasis(inner: &[Inline]) -> bool {
    matches!(inner.first(), Some(Inline::Emphasis(_)))
        || matches!(inner.last(), Some(Inline::Emphasis(_)))
}

fn escape_text(text: &str, out: &mut String) {
    for (at, c) in text.char_indices() {
        // A line break inside text (from `&#10;`) is not a soft break.
        match c {
            '\n' => {
                out.push_str("&#10;");
                continue;
            }
            '\r' => {
                out.push_str("&#13;");
                continue;
            }
            _ => {}
        }
        let escape = match c {
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' => true,
            '&' => starts_entity(&text[at..]),
            _ => false,
        };
        if escape {
            out.push('\\');
        }
        out.push(c);
    }
}

/// Whether `s` (starting at `&`) reads as an entity or numeric reference.
fn starts_entity(s: &str) -> bool {
    let name = s[1..]
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'#')
        .count();
    name > 0 && s.as_bytes().get(1 + name) == Some(&b';')
}

fn code_span(code: &str, out: &mut String) {
    let fence = "`".repeat(longest_run(code, '`') + 1);
    // One space each side is stripped on reading, so it protects a code that
    // starts or ends with a backtick or with a space.
    let pad = code.is_empty()
        || code.starts_with('`')
        || code.ends_with('`')
        || code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty();
    out.push_str(&fence);
    if pad {
        out.push(' ');
    }
    out.push_str(code);
    if pad {
        out.push(' ');
    }
    out.push_str(&fence);
}

/// A link whose only content is its own URL (or e-mail address) writes as
/// `<url>`, if CommonMark reads that back as the same link.
fn is_autolink(url: &str, content: &[Inline]) -> bool {
    let [Inline::Text(text)] = content else {
        return false;
    };
    let shown = url.strip_prefix("mailto:").unwrap_or(url);
    let scheme = url.split_once(':').is_some_and(|(s, _)| {
        (2..=32).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
    });
    text == shown
        && scheme
        && !url.chars().any(|c| {
            c.is_whitespace() || c.is_control() || c == '<' || c == '>' || c == '\\' || c == '&'
        })
        && (shown != url) == shown.contains('@')
}

/// `(url "title")`, using `<url>` when the plain form would not read back.
fn destination(url: &str, title: &str, out: &mut String) {
    out.push('(');
    let plain = !url.is_empty()
        && !url.chars().any(|c| {
            c.is_whitespace() || c.is_control() || matches!(c, '(' | ')' | '<' | '>' | '\\')
        });
    if plain {
        escape_url(url, out);
    } else {
        out.push('<');
        for (at, c) in url.char_indices() {
            if matches!(c, '<' | '>' | '\\') || c == '&' && starts_entity(&url[at..]) {
                out.push('\\');
            }
            out.push(c);
        }
        out.push('>');
    }
    if !title.is_empty() {
        out.push_str(" \"");
        for c in title.chars() {
            if matches!(c, '"' | '\\') || c == '&' {
                out.push('\\');
            }
            out.push(c);
        }
        out.push('"');
    }
    out.push(')');
}

fn escape_url(url: &str, out: &mut String) {
    for (at, c) in url.char_indices() {
        if c == '&' && starts_entity(&url[at..]) {
            out.push('\\');
        }
        out.push(c);
    }
}
