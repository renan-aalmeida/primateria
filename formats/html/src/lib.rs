#![deny(unsafe_code)]
//! Primateria HTML format crate: a `Document` as an HTML5 page, and an HTML
//! page or fragment read back into a `Document` (`HtmlDecoder`).
//!
//! The page holds `<meta charset="utf-8">`, the text of the first heading as
//! its `<title>`, and a body written byte for byte as the CommonMark reference
//! renderer writes it. Text is always escaped and the IR has no raw HTML, so
//! nothing in a document becomes markup it did not describe. As in cmark's
//! safe mode, a `javascript:`, `vbscript:`, `file:` or `data:` URL (other than
//! a PNG, GIF, JPEG or WebP image, or an SVG one that is shown and not linked to)
//! becomes an empty `href` or `src`.

mod decoder;
mod tree;

pub use decoder::{decode_page, HtmlDecoder, HtmlProbe};

use std::fmt::Write;

use primateria_core::table::end_at_header;
use primateria_core::{Align, Block, EncodeOptions, Encoder, Inline, Object, Result, Slot, Table};

#[derive(Debug, Default, Clone, Copy)]
pub struct HtmlEncoder;

impl Encoder for HtmlEncoder {
    /// `ClassMismatch` unless a document. Options are ignored.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let document = obj.document()?;
        let mut page = String::from("<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n");
        let title = document.blocks.iter().find_map(|block| match block {
            Block::Heading { content, .. } => Some(content),
            _ => None,
        });
        if let Some(title) = title {
            page.push_str("<title>");
            plain(title, &mut page);
            page.push_str("</title>\n");
        }
        page.push_str("</head>\n<body>\n");
        let mut body = Html {
            out: page,
            package: false,
        };
        let start = body.out.len();
        body.blocks(&document.blocks, false);
        if body.out.len() > start {
            body.cr();
        }
        body.out.push_str("</body>\n</html>\n");
        Ok(body.out.into_bytes())
    }
}

/// Blocks as the encoder writes a page's body, for formats that wrap pages
/// in a package (EPUB). The markup is also well-formed XML: void elements
/// close themselves (`<br />`) and text escapes `& < > "`. A column's alignment is
/// in `style`, since EPUB pages have no `align`.
pub fn body(blocks: &[Block]) -> String {
    let mut html = Html {
        out: String::new(),
        package: true,
    };
    html.blocks(blocks, false);
    if !html.out.is_empty() {
        html.cr();
    }
    html.out
}

/// Inlines as escaped plain text, as the encoder writes a page title.
pub fn plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    plain(inlines, &mut out);
    out
}

struct Html {
    out: String,
    /// For a page in a package, where `align` is not allowed.
    package: bool,
}

/// Leaves apart the cells merged over more than a browser takes, which would move
/// those after them.
fn split_largest(grid: &mut [Vec<Slot>]) {
    for row in 0..grid.len() {
        for column in 0..grid[row].len() {
            match grid[row][column] {
                Slot::Cell { rows, columns } if rows > 65_534 || columns > 1000 => {
                    for slots in &mut grid[row..row + rows] {
                        slots[column..column + columns].fill(Slot::Cell {
                            rows: 1,
                            columns: 1,
                        });
                    }
                }
                _ => {}
            }
        }
    }
}

/// `& < > "` as entities.
fn escape(s: &str, out: &mut String) {
    let mut rest = s;
    while let Some(at) = rest.find(['&', '<', '>', '"']) {
        out.push_str(&rest[..at]);
        out.push_str(match rest.as_bytes()[at] {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            _ => "&quot;",
        });
        rest = &rest[at + 1..];
    }
    out.push_str(rest);
}

/// URLs that run code or read local files when followed.
fn is_dangerous(url: &str) -> bool {
    let head = url.get(..16).unwrap_or(url).to_ascii_lowercase();
    if let Some(data) = head.strip_prefix("data:") {
        return !["png", "gif", "jpeg", "webp"]
            .iter()
            .any(|kind| data.starts_with(&format!("image/{kind}")));
    }
    ["javascript:", "vbscript:", "file:"]
        .iter()
        .any(|scheme| head.starts_with(scheme))
}

/// A URL for an attribute: percent-encoded the way commonmark.js does it
/// (existing `%XX` kept), then escaped. Dangerous URLs give nothing.
fn url(url: &str, out: &mut String) {
    if !is_dangerous(url) {
        escape_url(url, out);
    }
}

fn escape_url(url: &str, out: &mut String) {
    let bytes = url.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let escaped = b == b'%'
            && bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
            && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit);
        if escaped {
            out.push_str(&url[i..i + 3]);
            i += 3;
            continue;
        }
        if b == b'&' {
            out.push_str("&amp;");
        } else if b.is_ascii_alphanumeric() || b";/?:@=+$,-_.!~*'()#".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
        i += 1;
    }
}

/// Inlines as escaped text without markup, for `alt` and `<title>`.
fn plain(inlines: &[Inline], out: &mut String) {
    for inline in inlines {
        match inline {
            Inline::Text(text) | Inline::Code(text) => escape(text, out),
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Link {
                content: children, ..
            }
            | Inline::Image { alt: children, .. } => plain(children, out),
            Inline::SoftBreak | Inline::HardBreak => out.push('\n'),
            _ => {}
        }
    }
}

impl Html {
    /// A line ending unless the output already ends a line.
    fn cr(&mut self) {
        if !self.out.ends_with('\n') {
            self.out.push('\n');
        }
    }

    /// `tight`: paragraphs directly in an item of a tight list lose `<p>`.
    fn blocks(&mut self, blocks: &[Block], tight: bool) {
        for block in blocks {
            match block {
                Block::Paragraph(content) if tight => self.inlines(content),
                Block::Paragraph(content) => {
                    self.cr();
                    self.out.push_str("<p>");
                    self.inlines(content);
                    self.out.push_str("</p>");
                    self.cr();
                }
                Block::Heading { level, content } => {
                    self.cr();
                    let _ = write!(self.out, "<h{level}>");
                    self.inlines(content);
                    let _ = write!(self.out, "</h{level}>");
                    self.cr();
                }
                Block::ThematicBreak => {
                    self.cr();
                    self.out.push_str("<hr />");
                    self.cr();
                }
                Block::Quote(children) => {
                    self.cr();
                    self.out.push_str("<blockquote>");
                    self.cr();
                    self.blocks(children, false);
                    self.cr();
                    self.out.push_str("</blockquote>");
                    self.cr();
                }
                Block::List {
                    start,
                    tight,
                    items,
                } => {
                    let tag = if start.is_some() { "ol" } else { "ul" };
                    self.cr();
                    match start {
                        Some(start) if *start != 1 => {
                            let _ = write!(self.out, "<ol start=\"{start}\">");
                        }
                        _ => {
                            let _ = write!(self.out, "<{tag}>");
                        }
                    }
                    self.cr();
                    for item in items {
                        self.out.push_str("<li>");
                        self.blocks(item, *tight);
                        self.out.push_str("</li>");
                        self.cr();
                    }
                    self.cr();
                    let _ = write!(self.out, "</{tag}>");
                    self.cr();
                }
                Block::Code { info, text } => {
                    self.cr();
                    self.out.push_str("<pre><code");
                    if let Some(language) = info.split_whitespace().next() {
                        self.out.push_str(" class=\"language-");
                        escape(language, &mut self.out);
                        self.out.push('"');
                    }
                    self.out.push('>');
                    escape(text, &mut self.out);
                    self.out.push_str("</code></pre>");
                    self.cr();
                }
                Block::Table(table) if !table.rows.is_empty() => self.table(table),
                _ => {}
            }
        }
    }

    /// In the layout of cmark-gfm's tables.
    fn table(&mut self, table: &Table) {
        let mut grid = table.grid();
        if table.header {
            end_at_header(&mut grid);
        }
        split_largest(&mut grid);
        self.cr();
        self.out.push_str("<table>\n");
        let body = usize::from(table.header);
        for (at, (row, slots)) in table.rows.iter().zip(&grid).enumerate() {
            if at < body {
                self.out.push_str("<thead>\n");
            } else if at == body {
                self.out.push_str("<tbody>\n");
            }
            self.out.push_str("<tr>\n");
            let tag = if at < body { "th" } else { "td" };
            for (column, (cell, slot)) in row.iter().zip(slots).enumerate() {
                let Slot::Cell { rows, columns } = *slot else {
                    continue;
                };
                let _ = write!(self.out, "<{tag}");
                if let Some(Some(align)) = table.align.get(column) {
                    let side = match align {
                        Align::Center => "center",
                        Align::Right => "right",
                        _ => "left",
                    };
                    let _ = match self.package {
                        true => write!(self.out, " style=\"text-align: {side}\""),
                        false => write!(self.out, " align=\"{side}\""),
                    };
                }
                for (name, cells) in [("colspan", columns), ("rowspan", rows)] {
                    if cells > 1 {
                        let _ = write!(self.out, " {name}=\"{cells}\"");
                    }
                }
                self.out.push('>');
                self.inlines(cell);
                let _ = writeln!(self.out, "</{tag}>");
            }
            self.out.push_str("</tr>\n");
            if at < body {
                self.out.push_str("</thead>\n");
            }
        }
        if table.rows.len() > body {
            self.out.push_str("</tbody>\n");
        }
        self.out.push_str("</table>");
        self.cr();
    }

    fn inlines(&mut self, inlines: &[Inline]) {
        for inline in inlines {
            match inline {
                Inline::Text(text) => escape(text, &mut self.out),
                Inline::Code(code) => {
                    self.out.push_str("<code>");
                    escape(code, &mut self.out);
                    self.out.push_str("</code>");
                }
                Inline::Emphasis(children) => {
                    self.out.push_str("<em>");
                    self.inlines(children);
                    self.out.push_str("</em>");
                }
                Inline::Strong(children) => {
                    self.out.push_str("<strong>");
                    self.inlines(children);
                    self.out.push_str("</strong>");
                }
                Inline::Link {
                    url: href,
                    title,
                    content,
                } => {
                    self.out.push_str("<a href=\"");
                    url(href, &mut self.out);
                    self.out.push('"');
                    self.title(title);
                    self.out.push('>');
                    self.inlines(content);
                    self.out.push_str("</a>");
                }
                Inline::Image {
                    url: src,
                    title,
                    alt,
                    width,
                    height,
                } => {
                    self.out.push_str("<img src=\"");
                    // An image runs none of an SVG file's scripts; a link to it does.
                    if src.starts_with("data:image/svg+xml") {
                        escape_url(src, &mut self.out);
                    } else {
                        url(src, &mut self.out);
                    }
                    self.out.push_str("\" alt=\"");
                    plain(alt, &mut self.out);
                    self.out.push('"');
                    self.title(title);
                    for (name, side) in [("width", width), ("height", height)] {
                        if let Some(side) = side {
                            let _ = write!(self.out, " {name}=\"{side}\"");
                        }
                    }
                    self.out.push_str(" />");
                }
                Inline::SoftBreak => self.out.push('\n'),
                Inline::HardBreak => self.out.push_str("<br />\n"),
                _ => {}
            }
        }
    }

    fn title(&mut self, title: &str) {
        if !title.is_empty() {
            self.out.push_str(" title=\"");
            escape(title, &mut self.out);
            self.out.push('"');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use primateria_core::{Class, Decoder, Document, Error, Span, Value};

    fn encode(blocks: Vec<Block>) -> String {
        let bytes = HtmlEncoder
            .encode(
                &Object::Document(Document { blocks }),
                &EncodeOptions::default(),
            )
            .unwrap();
        String::from_utf8(bytes).unwrap()
    }

    fn text(s: &str) -> Inline {
        Inline::Text(s.into())
    }

    #[test]
    fn tables_as_cmark_gfm_writes_them_and_back() {
        let cell = |s: &str| vec![text(s)];
        let blocks = vec![
            Block::Table(Table::new(
                true,
                vec![vec![cell("a"), cell("b")], vec![cell("1"), vec![]]],
            )),
            Block::Table(Table::new(false, vec![vec![cell("x")]])),
        ];
        let page = encode(blocks.clone());
        assert!(page.contains(
            "<table>\n<thead>\n<tr>\n<th>a</th>\n<th>b</th>\n</tr>\n</thead>\n\
             <tbody>\n<tr>\n<td>1</td>\n<td></td>\n</tr>\n</tbody>\n</table>\n\
             <table>\n<tbody>\n<tr>\n<td>x</td>\n</tr>\n</tbody>\n</table>\n"
        ));
        let read = HtmlDecoder
            .decode(
                page.as_bytes(),
                &primateria_core::DecodeContext::new(&Default::default()),
            )
            .unwrap();
        assert_eq!(read.document().unwrap().blocks, blocks);
    }

    #[test]
    fn page_with_title_and_escaped_body() {
        let page = encode(vec![
            Block::Heading {
                level: 1,
                content: vec![text("A <b> & \"c\"")],
            },
            Block::Paragraph(vec![text("<script>x</script>")]),
        ]);
        assert_eq!(
            page,
            "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n\
             <title>A &lt;b&gt; &amp; &quot;c&quot;</title>\n</head>\n<body>\n\
             <h1>A &lt;b&gt; &amp; &quot;c&quot;</h1>\n\
             <p>&lt;script&gt;x&lt;/script&gt;</p>\n</body>\n</html>\n"
        );
    }

    #[test]
    fn empty_document_has_no_title() {
        assert_eq!(
            encode(Vec::new()),
            "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body>\n</body>\n</html>\n"
        );
    }

    #[test]
    fn urls_are_percent_encoded_and_dangerous_ones_dropped() {
        let mut out = String::new();
        url("/a b?x=1&y=%20ä\"", &mut out);
        assert_eq!(out, "/a%20b?x=1&amp;y=%20%C3%A4%22");
        for bad in [
            "javascript:alert(1)",
            "JaVaScRiPt:x",
            "vbscript:x",
            "file:///etc",
            "data:text/html,x",
        ] {
            assert!(is_dangerous(bad), "{bad}");
        }
        assert!(!is_dangerous("data:image/png;base64,AAAA"));
        assert!(!is_dangerous("https://example.com"));
    }

    #[test]
    fn an_svg_picture_is_shown_but_not_linked_to() {
        let url = || "data:image/svg+xml;base64,AAAA".to_owned();
        let page = encode(vec![Block::Paragraph(vec![Inline::Link {
            url: url(),
            title: String::new(),
            content: vec![Inline::Image {
                url: url(),
                title: String::new(),
                alt: Vec::new(),
                width: None,
                height: None,
            }],
        }])]);
        let picture = "<a href=\"\"><img src=\"data:image/svg+xml;base64,AAAA\" alt=\"\" /></a>";
        assert!(page.contains(picture), "{page}");
    }

    #[test]
    fn images_keep_their_size() {
        let page = encode(vec![Block::Paragraph(vec![Inline::Image {
            url: "a.png".into(),
            title: "b".into(),
            alt: Vec::new(),
            width: Some(120),
            height: Some(80),
        }])]);
        let image = "<img src=\"a.png\" alt=\"\" title=\"b\" width=\"120\" height=\"80\" />";
        assert!(page.contains(image), "{page}");
    }

    #[test]
    fn tables_keep_alignment_and_merged_cells() {
        let cell = |s: &str| vec![Inline::Text(s.into())];
        let mut table = Table::new(
            true,
            vec![
                vec![cell("a"), cell("b"), vec![]],
                vec![vec![], cell("c"), cell("d")],
                vec![cell("e"), vec![], cell("f")],
                vec![vec![], vec![]],
            ],
        );
        table.align = vec![None, Some(Align::Right), Some(Align::Center)];
        let span = |row, column, rows, columns| Span {
            row,
            column,
            rows,
            columns,
        };
        // The first goes on under the header, where another table body starts.
        table.spans = vec![span(0, 0, 2, 1), span(0, 1, 1, 2), span(2, 0, 2, 2)];
        let table = vec![Block::Table(table)];
        let rows = "<table>\n<thead>\n<tr>\n<th>a</th>\n\
            <th align=\"right\" colspan=\"2\">b</th>\n</tr>\n</thead>\n<tbody>\n\
            <tr>\n<td></td>\n<td align=\"right\">c</td>\n<td align=\"center\">d</td>\n</tr>\n\
            <tr>\n<td colspan=\"2\" rowspan=\"2\">e</td>\n<td align=\"center\">f</td>\n</tr>\n\
            <tr>\n</tr>\n</tbody>\n</table>\n";
        assert!(
            encode(table.clone()).contains(rows),
            "{}",
            encode(table.clone())
        );
        let styled = |side: &str| format!(" style=\"text-align: {side}\"");
        let rows = rows
            .replace(" align=\"right\"", &styled("right"))
            .replace(" align=\"center\"", &styled("center"));
        assert_eq!(body(&table).trim_start(), rows);
    }

    #[test]
    fn a_cell_wider_than_browsers_take_moves_no_other() {
        let mut table = Table::new(false, vec![vec![vec![]; 1001]]);
        table.spans = vec![Span {
            row: 0,
            column: 0,
            rows: 1,
            columns: 1001,
        }];
        let page = body(&[Block::Table(table.clone())]);
        assert_eq!(page.matches("<td></td>").count(), 1001);
        table.rows[0].pop();
        table.spans[0].columns = 1000;
        assert!(body(&[Block::Table(table)]).contains("<td colspan=\"1000\"></td>"));
    }

    #[test]
    fn other_classes_are_refused() {
        let err = HtmlEncoder
            .encode(&Object::Data(Value::Null), &EncodeOptions::default())
            .unwrap_err();
        assert!(matches!(
            err,
            Error::ClassMismatch {
                from: Class::Data,
                to: Class::Document
            }
        ));
    }
}
