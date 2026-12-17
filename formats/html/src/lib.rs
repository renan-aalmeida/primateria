#![deny(unsafe_code)]
//! Primateria HTML format crate: a `Document` as an HTML5 page, and an HTML
//! page or fragment read back into a `Document` (`HtmlDecoder`).
//!
//! The page holds `<meta charset="utf-8">`, the text of the first heading as
//! its `<title>`, and a body written byte for byte as the CommonMark reference
//! renderer writes it. Text is always escaped and the IR has no raw HTML, so
//! nothing in a document becomes markup it did not describe. As in cmark's
//! safe mode, a `javascript:`, `vbscript:`, `file:` or `data:` URL (other than
//! a PNG, GIF, JPEG or WebP image) becomes an empty `href` or `src`.

mod decoder;
mod tree;

pub use decoder::{HtmlDecoder, HtmlProbe};

use std::fmt::Write;

use primateria_core::{Block, EncodeOptions, Encoder, Inline, Object, Result};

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
        let mut body = Html { out: page };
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
/// close themselves (`<br />`) and text escapes `& < > "`.
pub fn body(blocks: &[Block]) -> String {
    let mut html = Html { out: String::new() };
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
    if is_dangerous(url) {
        return;
    }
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
                _ => {}
            }
        }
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
                } => {
                    self.out.push_str("<img src=\"");
                    url(src, &mut self.out);
                    self.out.push_str("\" alt=\"");
                    plain(alt, &mut self.out);
                    self.out.push('"');
                    self.title(title);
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
    use primateria_core::{Class, Document, Error, Value};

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
