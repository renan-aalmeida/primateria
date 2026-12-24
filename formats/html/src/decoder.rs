//! HTML → `Document`: the visible text of a page and the structure the IR
//! has a name for.

use std::borrow::Cow;

use primateria_core::picture::pixels;
use primateria_core::table::TableBuilder;
use primateria_core::text::{decode_text, decode_text_head, decode_windows_1252, InvalidText};
use primateria_core::{
    Align, Block, Confidence, DecodeContext, Decoder, Document, Error, Inline, Limits, Object,
    Probe, Result,
};

use crate::tree::{self, Element, Node, BLOCKS};

/// How much of the input the probe looks at.
const HEAD: usize = 1024;

/// Decodes an HTML page or fragment into a `Document`.
///
/// Kept: paragraphs, `h1`–`h6`, `blockquote`, `ul`/`ol`/`li` (with `start`),
/// `pre` (a `language-*` class on its `code` is the info string), `hr`,
/// `em`/`i`, `strong`/`b`, `code`/`kbd`/`samp`, links, images, `br` and
/// tables: a first row in `thead`, or of `th` cells only, is the header. A cell
/// with `colspan` or `rowspan` is a merged one, and columns that no row keeps
/// apart, with a cell that starts in each, are one: a title with `colspan="100"`
/// over three columns gives three. A column has the alignment (`text-align` in a
/// `style`, or `align`) that all its cells have, the header's aside. An image has
/// the `width` and `height` of its `style`, or else its attributes.
/// Other elements (`div`, `span`, `section`, ...) pass their content through.
/// Dropped with their content: `head`, `script`, `style`, `template`,
/// `noscript`, `iframe`, `svg`, `math`, `canvas`, `audio`, `video`, `object`,
/// form controls. Whitespace collapses as a browser shows it; a line break in
/// the source becomes a soft break.
///
/// Input is UTF-8, or UTF-16 with a BOM; bytes that are not valid UTF-8 are
/// read as Windows-1252, as browsers do. A `<meta charset>` is not followed.
///
/// Errors: `check_input_len`; `Corrupt("html: invalid UTF-16")`; `LimitExceeded("data depth")` for elements
/// nested past the data depth limit, `("data nodes")` for more elements and
/// text runs than the data node limit, or more covered table cells.
#[derive(Debug, Default, Clone, Copy)]
pub struct HtmlDecoder;

impl Decoder for HtmlDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        decode_page(input, ctx, &mut 0).map(Object::Document)
    }
}

/// Decodes one page of a file that holds several, as `HtmlDecoder` does. `covered` is
/// the running count of cells covered by merged ones, over the pages of the file: all
/// of them together must keep to the data node limit.
pub fn decode_page(input: &[u8], ctx: &DecodeContext<'_>, covered: &mut u64) -> Result<Document> {
    let limits = ctx.limits();
    limits.check_input_len(input.len())?;
    let text = match decode_text(input) {
        Ok(text) => text,
        // What a browser does with a page that is not UTF-8.
        Err(InvalidText::Utf8) => Cow::Owned(decode_windows_1252(input)),
        Err(InvalidText::Utf16) => return Err(Error::Corrupt("html: invalid UTF-16")),
    };
    let root = tree::parse(&text, limits)?;
    let mut covered = Covered {
        cells: covered,
        limits,
    };
    Ok(Document {
        blocks: blocks(&root.children, &mut covered)?,
    })
}

/// `Certain` when the text starts, after an XML declaration, comments and
/// whitespace, with `<!DOCTYPE html` or `<html`; `Weak` for any other text, so
/// a `.html` name always picks HTML (templates and fragments often start with
/// `<script>` or plain text); `No` for binary. Unnamed, a fragment goes to an
/// earlier `Weak` probe: XML's or Markdown's.
#[derive(Debug, Default, Clone, Copy)]
pub struct HtmlProbe;

impl Probe for HtmlProbe {
    fn probe(&self, input: &[u8]) -> Confidence {
        let Some(head) = decode_text_head(input, HEAD) else {
            // Not UTF-8: a Windows-1252 page is still text with a tag.
            let head = &input[..input.len().min(HEAD)];
            let text = head
                .iter()
                .all(|&b| b >= 0x20 || matches!(b, b'\t' | b'\n' | b'\r' | 0x0C));
            return if text && head.contains(&b'<') {
                Confidence::Weak
            } else {
                Confidence::No
            };
        };
        if head.contains('\0') {
            return Confidence::No;
        }
        let mut rest = head.trim_start();
        loop {
            if let Some(after) = rest.strip_prefix("<?xml") {
                rest = after.split_once("?>").map_or("", |(_, r)| r).trim_start();
            } else if let Some(after) = rest.strip_prefix("<!--") {
                rest = after.split_once("-->").map_or("", |(_, r)| r).trim_start();
            } else {
                break;
            }
        }
        let starts = |prefix: &str| {
            rest.get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        };
        let html_tag = starts("<html")
            && rest[5..]
                .chars()
                .next()
                .is_none_or(|c| c.is_whitespace() || c == '>');
        if starts("<!doctype html") || html_tag {
            return Confidence::Certain;
        }
        if head.is_empty() {
            return Confidence::No;
        }
        Confidence::Weak
    }
}

/// Elements dropped with all they hold.
const SKIP: &[&str] = &[
    "head", "script", "style", "template", "title", "noscript", "iframe", "svg", "math", "canvas",
    "audio", "video", "object", "embed", "select", "option", "datalist", "input", "textarea",
    "meta", "link", "base",
];

fn is_block(element: &Element) -> bool {
    BLOCKS.contains(&element.name.as_str())
}

/// The cells that merged ones cover, in all the tables of a file. A few bytes
/// of `colspan` and `rowspan` make many of them, so they count as nodes.
struct Covered<'l> {
    cells: &'l mut u64,
    limits: &'l Limits,
}

impl Covered<'_> {
    fn add(&mut self) -> Result<()> {
        *self.cells += 1;
        self.limits.check_data_nodes(*self.cells)
    }
}

/// The blocks of a block container's content.
fn blocks(children: &[Node], covered: &mut Covered<'_>) -> Result<Vec<Block>> {
    let mut out = Vec::new();
    let mut run = Vec::new();
    for node in children {
        block_node(node, &mut out, &mut run, covered)?;
    }
    flush(&mut out, &mut run);
    Ok(out)
}

/// Ends the paragraph that loose inline content was building.
fn flush(out: &mut Vec<Block>, run: &mut Vec<Inline>) {
    let content = tidy(std::mem::take(run));
    if !content.is_empty() {
        out.push(Block::Paragraph(content));
    }
}

fn block_node(
    node: &Node,
    out: &mut Vec<Block>,
    run: &mut Vec<Inline>,
    covered: &mut Covered<'_>,
) -> Result<()> {
    let Node::Element(element) = node else {
        inline_node(node, run);
        return Ok(());
    };
    let name = element.name.as_str();
    if SKIP.contains(&name) {
        return Ok(());
    }
    if !is_block(element) {
        if element.has_block {
            // An inline element around blocks (`<span><p>…</p></span>`) is a
            // container.
            for child in &element.children {
                block_node(child, out, run, covered)?;
            }
        } else {
            inline_node(node, run);
        }
        return Ok(());
    }
    flush(out, run);
    match name {
        "p" => {
            let content = tidy(inlines(&element.children));
            if !content.is_empty() {
                out.push(Block::Paragraph(content));
            }
        }
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => out.push(Block::Heading {
            level: name.as_bytes()[1] - b'0',
            content: tidy(inlines(&element.children)),
        }),
        "hr" => out.push(Block::ThematicBreak),
        "blockquote" => out.push(Block::Quote(blocks(&element.children, covered)?)),
        "ul" | "ol" | "menu" | "dir" => out.push(list(element, covered)?),
        "pre" => out.push(code(element)),
        "table" => table(element, out, covered)?,
        "tr" => {
            let content = tidy(row(element));
            if !content.is_empty() {
                out.push(Block::Paragraph(content));
            }
        }
        _ => out.extend(blocks(&element.children, covered)?),
    }
    Ok(())
}

fn list(element: &Element, covered: &mut Covered<'_>) -> Result<Block> {
    let start = (element.name == "ol").then(|| {
        element
            .attr("start")
            .and_then(|start| start.trim().parse().ok())
            .unwrap_or(1)
    });
    let mut items: Vec<Vec<Block>> = Vec::new();
    let mut tight = true;
    for child in &element.children {
        match child {
            Node::Element(item) if item.name == "li" => {
                tight &= !item
                    .children
                    .iter()
                    .any(|c| matches!(c, Node::Element(e) if e.name == "p"));
                items.push(blocks(&item.children, covered)?);
            }
            // A list right inside a list belongs to the item before it.
            Node::Element(nested) if matches!(nested.name.as_str(), "ul" | "ol") => {
                let nested = list(nested, covered)?;
                match items.last_mut() {
                    Some(item) => item.push(nested),
                    None => items.push(vec![nested]),
                }
            }
            other => {
                let stray = blocks(std::slice::from_ref(other), covered)?;
                if !stray.is_empty() {
                    items.push(stray);
                }
            }
        }
    }
    Ok(Block::List {
        start,
        tight,
        items,
    })
}

fn code(element: &Element) -> Block {
    let mut info = String::new();
    for child in &element.children {
        if let Node::Element(code) = child {
            if code.name == "code" {
                let class = code.attr("class").unwrap_or("");
                if let Some(language) = class
                    .split_ascii_whitespace()
                    .find_map(|c| c.strip_prefix("language-"))
                {
                    info = language.to_owned();
                }
            }
        }
    }
    let mut text = String::new();
    text_content(&element.children, &mut text);
    // A newline right after `<pre>` is not content.
    if let Some(Node::Text(first)) = element.children.first() {
        if first.starts_with('\n') {
            text.remove(0);
        }
    }
    let text = text.replace("\r\n", "\n");
    let mut text = text.replace('\r', "\n");
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    Block::Code { info, text }
}

/// All the text inside, `<br>` as a newline.
fn text_content(children: &[Node], out: &mut String) {
    for child in children {
        match child {
            Node::Text(text) => out.push_str(text),
            Node::Element(element) if element.name == "br" => out.push('\n'),
            Node::Element(element) if SKIP.contains(&element.name.as_str()) => {}
            Node::Element(element) => text_content(&element.children, out),
        }
    }
}

/// A table's rows from its `tr`, also inside `thead`, `tbody` and `tfoot`,
/// after its `caption` as a paragraph. Nothing for a table without cells.
/// Every position a merged cell covers gets an empty cell, so the cells after
/// it stay in their columns; then those that no row keeps apart are joined.
fn table(element: &Element, out: &mut Vec<Block>, covered: &mut Covered<'_>) -> Result<()> {
    let mut table = TableBuilder::default();
    let mut header = false;
    // For each column, how many more rows a cell above covers.
    let mut held: Vec<usize> = Vec::new();
    let mut add = |tr: &Element, in_head: bool, held: &mut Vec<usize>| -> Result<()> {
        let mut all_th = true;
        for child in &tr.children {
            if let Node::Element(cell) = child {
                if matches!(cell.name.as_str(), "td" | "th") {
                    all_th &= cell.name == "th";
                    while held.get(table.width()).is_some_and(|&left| left > 0) {
                        held[table.width()] -= 1;
                        covered.add()?;
                        table.below();
                    }
                    let below = match span(cell, "rowspan", 65_534) {
                        0 => 65_534,
                        rows => rows,
                    } - 1;
                    let first = table.width();
                    let paragraph = cell.children.iter().find_map(|child| match child {
                        Node::Element(child) if is_block(child) => text_align(child),
                        _ => None,
                    });
                    let align = paragraph
                        .or_else(|| text_align(cell))
                        .or_else(|| text_align(tr));
                    table.cell(tidy(inlines(&cell.children)), align.and_then(side));
                    for column in first..first + span(cell, "colspan", 1000).max(1) {
                        if column == held.len() {
                            held.push(0);
                        }
                        held[column] = held[column].saturating_sub(1).max(below);
                        if column > first {
                            covered.add()?;
                            table.covered();
                        }
                    }
                }
            }
        }
        // Columns past the last cell that one above still covers.
        while let Some(left) = held.get_mut(table.width()) {
            covered.add()?;
            if *left > 0 {
                *left -= 1;
                table.below();
            } else {
                table.gap();
            }
        }
        // So that later rows do not walk columns nothing covers.
        while held.last() == Some(&0) {
            held.pop();
        }
        if table.is_empty() && table.width() > 0 {
            header = in_head || all_th;
        }
        table.end_row();
        Ok(())
    };
    for child in &element.children {
        let Node::Element(part) = child else { continue };
        match part.name.as_str() {
            "tr" => add(part, false, &mut held)?,
            "caption" => {
                let caption = tidy(inlines(&part.children));
                if !caption.is_empty() {
                    out.push(Block::Paragraph(caption));
                }
            }
            "thead" | "tbody" | "tfoot" => {
                // A `rowspan` ends with its section.
                held.clear();
                for row in &part.children {
                    if let Node::Element(tr) = row {
                        if tr.name == "tr" {
                            add(tr, part.name == "thead", &mut held)?;
                        }
                    }
                }
                held.clear();
            }
            _ => {}
        }
    }
    // A title with `colspan="100"` does not make a table 100 columns wide.
    out.extend(table.end(header).map(Block::Table));
    Ok(())
}

/// Where an element's `style`, or else its `align`, puts its text.
fn text_align(element: &Element) -> Option<&str> {
    style(element, "text-align").or_else(|| element.attr("align"))
}

/// What an element's `style` sets `property` to.
fn style<'a>(element: &'a Element, property: &str) -> Option<&'a str> {
    let rules = element.attr("style")?.split(';');
    let mut values = rules.filter_map(|rule| {
        let (name, value) = rule.split_once(':')?;
        let value = value.split('!').next()?.trim();
        name.trim().eq_ignore_ascii_case(property).then_some(value)
    });
    values.next_back()
}

/// What an image's `style`, or else its attribute, says of a side, in pixels.
fn length(image: &Element, side: &str) -> Option<u32> {
    pixels(style(image, side).or_else(|| image.attr(side))?)
}

/// The alignment a value of `text-align` or `align` names. Justified text has none.
fn side(value: &str) -> Option<Align> {
    match value.trim().to_ascii_lowercase().as_str() {
        "left" | "start" => Some(Align::Left),
        "center" => Some(Align::Center),
        "right" | "end" => Some(Align::Right),
        _ => None,
    }
}

/// The whole number an attribute starts with, at most `most`; 1 without one.
fn span(cell: &Element, name: &str, most: usize) -> usize {
    let value = cell.attr(name).unwrap_or("").trim_start();
    let value = value.strip_prefix('+').unwrap_or(value);
    let mut digits = value.bytes().take_while(u8::is_ascii_digit).peekable();
    if digits.peek().is_none() {
        return 1;
    }
    digits.fold(0, |n, digit| (n * 10 + usize::from(digit - b'0')).min(most))
}

/// A table row's cells, ` | ` between them.
fn row(element: &Element) -> Vec<Inline> {
    let mut out = Vec::new();
    for child in &element.children {
        match child {
            Node::Element(cell) if matches!(cell.name.as_str(), "td" | "th") => {
                if !out.is_empty() {
                    out.push(Inline::Text(" | ".into()));
                }
                out.extend(tidy(inlines(&cell.children)));
            }
            // White space between cells is not rendered.
            Node::Text(text) if text.trim().is_empty() => {}
            other => inline_node(other, &mut out),
        }
    }
    out
}

fn inlines(children: &[Node]) -> Vec<Inline> {
    let mut run = Vec::new();
    for child in children {
        inline_node(child, &mut run);
    }
    run
}

fn inline_node(node: &Node, run: &mut Vec<Inline>) {
    let element = match node {
        Node::Text(text) => {
            push_text(run, text);
            return;
        }
        Node::Element(element) => element,
    };
    let name = element.name.as_str();
    if SKIP.contains(&name) {
        return;
    }
    match name {
        "br" => run.push(Inline::HardBreak),
        "em" | "i" | "cite" | "dfn" | "var" => {
            run.push(Inline::Emphasis(inlines(&element.children)));
        }
        "strong" | "b" => run.push(Inline::Strong(inlines(&element.children))),
        "code" | "kbd" | "samp" | "tt" => {
            let mut code = String::new();
            text_content(&element.children, &mut code);
            let code = code.replace(['\r', '\n'], " ");
            if !code.is_empty() {
                run.push(Inline::Code(code));
            }
        }
        "a" => match element.attr("href") {
            Some(url) => run.push(Inline::Link {
                url: url.trim().to_owned(),
                title: element.attr("title").unwrap_or("").to_owned(),
                content: inlines(&element.children),
            }),
            None => run.extend(inlines(&element.children)),
        },
        "img" => {
            let alt = element.attr("alt").unwrap_or("");
            run.push(Inline::Image {
                url: element.attr("src").unwrap_or("").trim().to_owned(),
                title: element.attr("title").unwrap_or("").to_owned(),
                alt: if alt.is_empty() {
                    Vec::new()
                } else {
                    vec![Inline::Text(alt.to_owned())]
                },
                width: length(element, "width"),
                height: length(element, "height"),
            });
        }
        "tr" => run.extend(row(element)),
        _ if is_block(element) => {
            // A block inside inline content runs on, set apart by a break.
            run.push(Inline::Text("\n".into()));
            run.extend(inlines(&element.children));
            run.push(Inline::Text("\n".into()));
        }
        _ => run.extend(inlines(&element.children)),
    }
}

/// Text with each whitespace run cut to one space, or to one `\n` when the
/// run holds a line break; `tidy` drops what a browser would not show.
fn push_text(run: &mut Vec<Inline>, text: &str) {
    let mut out = String::with_capacity(text.len());
    let mut space: Option<char> = None;
    for c in text.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C') {
            let newline = matches!(c, '\n' | '\r');
            space = Some(if newline || space == Some('\n') {
                '\n'
            } else {
                ' '
            });
            continue;
        }
        if let Some(s) = space.take() {
            out.push(s);
        }
        out.push(c);
    }
    if let Some(s) = space {
        out.push(s);
    }
    match run.last_mut() {
        Some(Inline::Text(last)) => last.push_str(&out),
        _ => run.push(Inline::Text(out)),
    }
}

/// Collapses whitespace across element edges, trims both ends, makes each
/// `\n` a soft break and drops what ends up empty.
fn tidy(mut content: Vec<Inline>) -> Vec<Inline> {
    let mut after_space = true;
    collapse(&mut content, &mut after_space);
    while trim_end(&mut content) {}
    split_breaks(content)
}

fn collapse(content: &mut [Inline], after_space: &mut bool) {
    for inline in content {
        match inline {
            Inline::Text(text) => {
                let mut out = String::with_capacity(text.len());
                for c in text.chars() {
                    if c == ' ' || c == '\n' {
                        if *after_space {
                            // A newline outranks the space before it.
                            if c == '\n' && out.ends_with(' ') {
                                out.pop();
                                out.push('\n');
                            }
                            continue;
                        }
                        *after_space = true;
                    } else {
                        *after_space = false;
                    }
                    out.push(c);
                }
                *text = out;
            }
            Inline::HardBreak => *after_space = true,
            Inline::Emphasis(inner) | Inline::Strong(inner) => collapse(inner, after_space),
            Inline::Link { content, .. } => collapse(content, after_space),
            _ => *after_space = false,
        }
    }
}

/// Removes trailing whitespace and a final hard break; true if it changed
/// anything.
fn trim_end(content: &mut Vec<Inline>) -> bool {
    match content.last_mut() {
        Some(Inline::Text(text)) => {
            let trimmed = text.trim_end_matches([' ', '\n']).len();
            if trimmed == 0 {
                content.pop();
                return true;
            }
            let changed = trimmed < text.len();
            text.truncate(trimmed);
            changed
        }
        Some(Inline::HardBreak) => {
            content.pop();
            true
        }
        Some(Inline::Emphasis(inner) | Inline::Strong(inner)) => {
            let changed = trim_end(inner);
            if inner.is_empty() {
                content.pop();
                return true;
            }
            changed
        }
        _ => false,
    }
}

fn split_breaks(content: Vec<Inline>) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::with_capacity(content.len());
    for inline in content {
        match inline {
            Inline::Text(text) => {
                for (n, line) in text.split('\n').enumerate() {
                    if n > 0 {
                        out.push(Inline::SoftBreak);
                    }
                    match out.last_mut() {
                        _ if line.is_empty() => {}
                        Some(Inline::Text(last)) => last.push_str(line),
                        _ => out.push(Inline::Text(line.to_owned())),
                    }
                }
            }
            Inline::Emphasis(inner) => {
                let inner = split_breaks(inner);
                if !inner.is_empty() {
                    out.push(Inline::Emphasis(inner));
                }
            }
            Inline::Strong(inner) => {
                let inner = split_breaks(inner);
                if !inner.is_empty() {
                    out.push(Inline::Strong(inner));
                }
            }
            Inline::Link {
                url,
                title,
                content,
            } => out.push(Inline::Link {
                url,
                title,
                content: split_breaks(content),
            }),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use primateria_core::{Limits, Span, Table};

    fn decode(html: &str) -> Vec<Block> {
        let object = HtmlDecoder
            .decode(html.as_bytes(), &DecodeContext::new(&Limits::default()))
            .unwrap();
        object.as_document().unwrap().blocks.clone()
    }

    fn text(s: &str) -> Inline {
        Inline::Text(s.into())
    }

    fn paragraph(s: &str) -> Block {
        Block::Paragraph(vec![text(s)])
    }

    fn table(header: bool, rows: &[&[&str]]) -> Block {
        merged(header, rows, &[])
    }

    /// With the row, column, rows and columns of each merged cell.
    fn merged(header: bool, rows: &[&[&str]], spans: &[[usize; 4]]) -> Block {
        let cell = |s: &&str| match *s {
            "" => Vec::new(),
            s => vec![text(s)],
        };
        let row = |row: &&[&str]| row.iter().map(cell).collect();
        let mut table = Table::new(header, rows.iter().map(row).collect());
        let span = |&[row, column, rows, columns]: &[usize; 4]| Span {
            row,
            column,
            rows,
            columns,
        };
        table.spans = spans.iter().map(span).collect();
        Block::Table(table)
    }

    #[test]
    fn tables_keep_rows_cells_and_header() {
        let page = "<table>\n<thead>\n<tr>\n<th>Col A</th>\n<th>Col B</th>\n</tr>\n</thead>\n\
            <tbody>\n<tr>\n  <td>1</td>\n  <td>2</td>\n</tr>\n</tbody>\n</table>\n";
        assert_eq!(
            decode(page),
            vec![table(true, &[&["Col A", "Col B"], &["1", "2"]])]
        );
        // A caption comes first; no `th` and no `thead`: no header.
        let page = "<table><caption>Prices</caption><tr><td>a<td><b>b</b></tr><tr><td>c</table>";
        assert_eq!(
            decode(page),
            vec![
                paragraph("Prices"),
                Block::Table(Table::new(
                    false,
                    vec![
                        vec![vec![text("a")], vec![Inline::Strong(vec![text("b")])]],
                        vec![vec![text("c")]],
                    ]
                )),
            ]
        );
        assert!(decode("<table><tr></tr></table>").is_empty());
    }

    const MERGED: &str = "<table><thead><tr><th>Item<th>Jan<th>Fev<th>Total</thead><tbody>\
        <tr><td>A<td colspan=2>sem venda<td>0<tr><td rowspan=2>B<td>1<td>2<td>3\
        <tr><td>4<td>5<td>9</tbody></table>";

    #[test]
    fn merged_cells_keep_the_columns() {
        assert_eq!(
            decode(MERGED),
            [merged(
                true,
                &[
                    &["Item", "Jan", "Fev", "Total"],
                    &["A", "sem venda", "", "0"],
                    &["B", "1", "2", "3"],
                    &["", "4", "5", "9"],
                ],
                &[[1, 1, 1, 2], [2, 0, 2, 1]]
            )]
        );
    }

    #[test]
    fn merged_cells_end_where_a_browser_ends_them() {
        for (page, rows) in [
            // At the end of its section.
            (
                "<table><thead><tr><th rowspan=2>a<th>b</thead><tbody><tr><td>1<td>2</table>",
                table(true, &[&["a", "b"], &["1", "2"]]),
            ),
            (
                "<table><tr><td rowspan=2>a<td>b<tbody><tr><td>1<td>2</table>",
                table(false, &[&["a", "b"], &["1", "2"]]),
            ),
            (
                "<table><tbody><tr><td rowspan=2>a<td>b</tbody><tr><td>1<td>2</table>",
                table(false, &[&["a", "b"], &["1", "2"]]),
            ),
            // 0 is every row left in the section.
            (
                "<table><tr><td rowspan=0>a<td>1<tr><td>2<tr><td>3</table>",
                merged(
                    false,
                    &[&["a", "1"], &["", "2"], &["", "3"]],
                    &[[0, 0, 3, 1]],
                ),
            ),
            // No number, or none that counts.
            (
                "<table><tr><td colspan=0>a<td colspan=x>b<td>c</table>",
                table(false, &[&["a", "b", "c"]]),
            ),
            // A row of covered cells only.
            (
                "<table><tr><td rowspan=2>a<td rowspan=2>b<tr></tr><tr><td>c<td>d</table>",
                merged(
                    false,
                    &[&["a", "b"], &["", ""], &["c", "d"]],
                    &[[0, 0, 2, 1], [0, 1, 2, 1]],
                ),
            ),
            // Wider than the table.
            (
                "<table><tr><th colspan=100>t<tr><td>a<td>b<td>c</table>",
                merged(true, &[&["t", "", ""], &["a", "b", "c"]], &[[0, 0, 1, 3]]),
            ),
            // Over a column still covered from above, which keeps counting down.
            (
                "<table><tr><td>a<td rowspan=3>b<tr><td colspan=2>c<tr><td>d</table>",
                merged(
                    false,
                    &[&["a", "b"], &["c", ""], &["d", ""]],
                    &[[1, 0, 1, 2]],
                ),
            ),
            // Another table's cells, inside one of this.
            (
                "<table><tr><td><table><tr><td colspan=3>x</table><td>y</table>",
                table(false, &[&["x", "y"]]),
            ),
        ] {
            assert_eq!(decode(page), [rows], "{page}");
        }
    }

    #[test]
    fn columns_that_no_row_keeps_apart_are_one() {
        for (page, rows) in [
            // The merged cell is the only one of its column.
            (
                "<table><tr><td rowspan=3>Colors</tr><tr><td>red</tr><tr><td>blue</table>",
                merged(
                    false,
                    &[&["Colors"], &["", "red"], &["", "blue"]],
                    &[[0, 0, 3, 1]],
                ),
            ),
            // `C` is not under `D`, which the second row still has.
            (
                "<table><tr><td colspan=2>x<td rowspan=2>D<tr><td>w<td>C</table>",
                merged(
                    false,
                    &[&["x", "", "D"], &["w", "C", ""]],
                    &[[0, 0, 1, 2], [0, 2, 2, 1]],
                ),
            ),
            // The second row has nothing under `y`.
            (
                "<table><tr><td colspan=2>x<td>y<td rowspan=2>D<tr><td>w<td>C</table>",
                merged(false, &[&["x", "y", "D"], &["w", "C", ""]], &[[0, 2, 2, 1]]),
            ),
        ] {
            assert_eq!(decode(page), [rows], "{page}");
        }
    }

    #[test]
    fn columns_keep_their_alignment() {
        use Align::{Center, Left, Right};
        let rows = |cells: &str| format!("<table><tr><th align=center>h</tr>{cells}</table>");
        for (cells, align) in [
            // As cmark-gfm, pandoc, and Word and LibreOffice write it.
            ("<tr><td align=right>1<td align=LEFT>2", [Right, Left]),
            (
                "<tr><td style='color: red; text-align: right;'>1<td style=TEXT-ALIGN:center>2",
                [Right, Center],
            ),
            (
                "<tr><td><p align=center>1</p><td align=center><p style='text-align:end'>2</p>",
                [Center, Right],
            ),
            // The row's, unless the cell has its own; and `style` over `align`.
            (
                "<tr align=right><td>1<td align=right style=text-align:start!important>2",
                [Right, Left],
            ),
        ] {
            let Block::Table(table) = &decode(&rows(cells))[0] else {
                panic!("{cells}");
            };
            assert_eq!(table.align, align.map(Some), "{cells}");
        }
        // None that every cell has, or justified.
        for cells in [
            "<tr><td align=right>1<tr><td>2",
            "<tr align=right><td align=justify>1",
            "<tr><td align=char>1<td style=text-align>2",
        ] {
            assert_eq!(decode(&rows(cells)).len(), 1);
            let Block::Table(table) = &decode(&rows(cells))[0] else {
                panic!("{cells}");
            };
            assert_eq!(table.align, [], "{cells}");
        }
    }

    #[test]
    fn covered_cells_count_as_nodes() {
        let limits = Limits {
            max_data_nodes: 100,
            ..Limits::default()
        };
        for page in [
            // Two tables, neither past the limit alone.
            "<table><tr><td colspan=60>a<td>b</table>".repeat(2),
            // From above, before a cell and after the last one.
            "<table><tr><td colspan=30 rowspan=0>a".to_owned() + &"<tr><td>b".repeat(3),
            "<table><tr><td colspan=30 rowspan=0>a".to_owned() + &"<tr></tr>".repeat(3),
        ] {
            let result = HtmlDecoder.decode(page.as_bytes(), &DecodeContext::new(&limits));
            assert!(
                matches!(result, Err(Error::LimitExceeded("data nodes"))),
                "{page}"
            );
        }
    }

    #[test]
    fn page_with_implied_end_tags_and_hidden_parts() {
        let page = "<!DOCTYPE html>\n<html><head><title>T</title>\n<style>p{}</style>\
            <script>if (a < b) document.write('<p>x</p>')</script>\n\
            <BODY>\n<h1 class=t>Caf&eacute; &amp; p&atilde;o</h1>\n\
            <p>One <b>bold</b>\n<i>move</i>,<br>next&nbsp;line\n<p>Two &lt;p&gt; <!-- note -->\
            <a href=\"/x?a=1&amp;b=2\" title='T'>link</a>\n\
            <ul><li>a<li>b<ul><li>c</ul></ul>\n<ol start=3><li><p>x</p></ol>\n\
            <pre>\n<code class=\"lang language-rust\">fn main() {}\n</code></pre>\n\
            <table><tr><th>k<th>v<tr><td>1<td>2</table><hr>\
            <div>loose <span><p>in span</p></span> text</div>\
            <img src=a.png alt=\"A cat\"><noscript>enable JS</noscript>";
        assert_eq!(
            decode(page),
            vec![
                Block::Heading {
                    level: 1,
                    content: vec![text("Café & pão")],
                },
                Block::Paragraph(vec![
                    text("One "),
                    Inline::Strong(vec![text("bold")]),
                    Inline::SoftBreak,
                    Inline::Emphasis(vec![text("move")]),
                    text(","),
                    Inline::HardBreak,
                    text("next\u{a0}line"),
                ]),
                Block::Paragraph(vec![
                    text("Two <p> "),
                    Inline::Link {
                        url: "/x?a=1&b=2".into(),
                        title: "T".into(),
                        content: vec![text("link")],
                    },
                ]),
                Block::List {
                    start: None,
                    tight: true,
                    items: vec![
                        vec![paragraph("a")],
                        vec![
                            paragraph("b"),
                            Block::List {
                                start: None,
                                tight: true,
                                items: vec![vec![paragraph("c")]],
                            },
                        ],
                    ],
                },
                Block::List {
                    start: Some(3),
                    tight: false,
                    items: vec![vec![paragraph("x")]],
                },
                Block::Code {
                    info: "rust".into(),
                    text: "fn main() {}\n".into(),
                },
                table(true, &[&["k", "v"], &["1", "2"]]),
                Block::ThematicBreak,
                paragraph("loose"),
                paragraph("in span"),
                paragraph("text"),
                Block::Paragraph(vec![Inline::Image {
                    url: "a.png".into(),
                    title: String::new(),
                    alt: vec![text("A cat")],
                    width: None,
                    height: None,
                }]),
            ]
        );
    }

    #[test]
    fn images_have_the_size_that_the_page_says() {
        let sizes = [
            ("width=120 height='80'", (Some(120), Some(80))),
            ("height=\"80px\"", (None, Some(80))),
            ("width=50% height=0", (None, None)),
            ("style='width: 1in; max-width: 9px'", (Some(96), None)),
            // The style wins.
            (
                "width=120 height=80 style='WIDTH:60pt;height:auto'",
                (Some(80), None),
            ),
        ];
        for (attributes, expected) in sizes {
            let page = decode(&format!("<p><img src=a.png {attributes}>"));
            let [Block::Paragraph(content)] = page.as_slice() else {
                panic!("{page:?}");
            };
            let [Inline::Image { width, height, .. }] = content.as_slice() else {
                panic!("{page:?}");
            };
            assert_eq!((*width, *height), expected, "{attributes}");
        }
    }

    #[test]
    fn fragments_and_stray_markup() {
        assert_eq!(
            decode("plain <3 text & more"),
            vec![paragraph("plain <3 text & more")]
        );
        assert_eq!(
            decode("</p>a</div><p>b"),
            vec![paragraph("a"), paragraph("b")]
        );
        assert_eq!(
            decode("<p>unterminated <b>bold"),
            vec![Block::Paragraph(vec![
                text("unterminated "),
                Inline::Strong(vec![text("bold")]),
            ])]
        );
        assert_eq!(decode("<script>never closed <p>x"), vec![]);
        assert_eq!(decode("<p>a <em> </em> b</p>"), vec![paragraph("a b")]);
        assert_eq!(decode(""), vec![]);
    }

    #[test]
    fn nesting_past_the_depth_limit_is_refused() {
        let deep = "<div>".repeat(10_000);
        let result = HtmlDecoder.decode(deep.as_bytes(), &DecodeContext::new(&Limits::default()));
        assert!(matches!(result, Err(Error::LimitExceeded("data depth"))));
    }

    #[test]
    fn probe() {
        assert_eq!(HtmlProbe.probe(b"<!doctype HTML><p>x"), Confidence::Certain);
        assert_eq!(
            HtmlProbe.probe(b"<?xml version=\"1.0\"?>\n<!-- c -->\n<html xmlns=\"x\">"),
            Confidence::Certain
        );
        assert_eq!(HtmlProbe.probe(b"<div>hi</div>"), Confidence::Weak);
        assert_eq!(HtmlProbe.probe(b"<htmlx>"), Confidence::Weak);
        assert_eq!(HtmlProbe.probe(b""), Confidence::No);
        assert_eq!(HtmlProbe.probe(b"\x89PNG\0"), Confidence::No);
        assert_eq!(HtmlProbe.probe(b"<p>\xA9 2014</p>"), Confidence::Weak);
        assert_eq!(
            HtmlProbe.probe(b"\xFF\xD8\xFF\xE0\0\x10JFIF"),
            Confidence::No
        );
    }

    #[test]
    fn a_page_that_is_not_utf8_reads_as_windows_1252() {
        assert_eq!(
            decode("<p>\u{A9} 2014</p>"),
            decode_bytes(b"<p>\xA9 2014</p>")
        );
    }

    fn decode_bytes(html: &[u8]) -> Vec<Block> {
        let object = HtmlDecoder
            .decode(html, &DecodeContext::new(&Limits::default()))
            .unwrap();
        object.as_document().unwrap().blocks.clone()
    }
}
