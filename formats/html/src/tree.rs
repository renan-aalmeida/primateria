//! A forgiving HTML parser: tags, attributes, character references and the
//! implied end tags real pages lean on (`<p>` closed by the next block, `<li>`
//! by the next item, `<head>` by the first body element), into a small tree.
//! It is not the full HTML5 tree builder: misnested formatting tags are closed,
//! not reopened, and tables are not reordered.

use primateria_core::{entities, Limits, Result};

pub(crate) enum Node {
    Text(String),
    Element(Element),
}

pub(crate) struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
    /// Whether a block element is somewhere inside.
    pub has_block: bool,
}

impl Element {
    fn new(name: String, attrs: Vec<(String, String)>) -> Self {
        Element {
            name,
            attrs,
            children: Vec::new(),
            has_block: false,
        }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Elements with no content and no end tag.
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Elements whose content is text up to their end tag, not markup.
const RAW: &[&str] = &[
    "script", "style", "xmp", "iframe", "noembed", "noframes", "noscript",
];

/// Like `RAW`, but character references still apply.
const RCDATA: &[&str] = &["textarea", "title"];

/// Block elements: they end a paragraph and start their own.
pub(crate) const BLOCKS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "caption",
    "center",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "html",
    "legend",
    "li",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "search",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

/// Start tags that close an open `<p>`.
const CLOSES_P: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "li",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "search",
    "section",
    "summary",
    "table",
    "ul",
];

/// What a `<head>` may hold; any other start tag ends it.
const HEAD: &[&str] = &[
    "base", "link", "meta", "noscript", "script", "style", "template", "title",
];

/// Elements an implied end tag does not reach past.
const SCOPE: &[&str] = &[
    "#root", "html", "body", "table", "td", "th", "caption", "button", "template", "object",
    "marquee", "applet",
];

const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

pub(crate) fn parse(s: &str, limits: &Limits) -> Result<Element> {
    let mut tree = Tree {
        stack: vec![Element::new("#root".into(), Vec::new())],
        nodes: 0,
        limits,
    };
    let bytes = s.as_bytes();
    let mut pos = 0;
    let mut text_start = 0;
    while let Some(offset) = memchr(b'<', &bytes[pos..]) {
        let at = pos + offset;
        let rest = &s[at..];
        let next = bytes.get(at + 1).copied();
        let markup_end = if rest.starts_with("<!--") {
            Some(find_from(s, at + 4, "-->").map_or(s.len(), |end| end + 3))
        } else if matches!(next, Some(b'!' | b'?')) {
            Some(find_from(s, at, ">").map_or(s.len(), |end| end + 1))
        } else if next == Some(b'/') && bytes.get(at + 2).is_some_and(u8::is_ascii_alphabetic) {
            let (name, end) = tag_name(s, at + 2);
            let end = find_from(s, end, ">").map_or(s.len(), |end| end + 1);
            tree.text(&s[text_start..at])?;
            tree.end(&name);
            text_start = end;
            pos = end;
            continue;
        } else if next.is_some_and(|b| b.is_ascii_alphabetic()) {
            let (name, attrs, end) = start_tag(s, at + 1);
            tree.text(&s[text_start..at])?;
            let mut end = end;
            if RAW.contains(&name.as_str()) || RCDATA.contains(&name.as_str()) {
                let close = find_end_tag(s, end, &name);
                let content = &s[end..close];
                let content = if RCDATA.contains(&name.as_str()) {
                    decode_references(content)
                } else {
                    content.to_owned()
                };
                tree.start(name.clone(), attrs)?;
                tree.raw_text(content)?;
                tree.end(&name);
                end = find_from(s, close, ">").map_or(s.len(), |end| end + 1);
            } else {
                tree.start(name, attrs)?;
            }
            text_start = end;
            pos = end;
            continue;
        } else {
            None
        };
        match markup_end {
            Some(end) => {
                tree.text(&s[text_start..at])?;
                text_start = end;
                pos = end;
            }
            // A `<` that starts no markup is text.
            None => pos = at + 1,
        }
    }
    tree.text(&s[text_start..])?;
    while tree.stack.len() > 1 {
        tree.pop();
    }
    Ok(tree.stack.pop().expect("root"))
}

struct Tree<'l> {
    stack: Vec<Element>,
    nodes: u64,
    limits: &'l Limits,
}

impl Tree<'_> {
    fn count(&mut self) -> Result<()> {
        self.nodes += 1;
        self.limits.check_data_nodes(self.nodes)
    }

    fn current(&mut self) -> &mut Element {
        self.stack.last_mut().expect("root")
    }

    fn text(&mut self, raw: &str) -> Result<()> {
        if raw.is_empty() {
            return Ok(());
        }
        let text = decode_references(raw);
        if !text.trim_matches(is_space).is_empty() && self.open("head").is_some() {
            // Text closes an unclosed head, as a body element would.
            self.close("head");
        }
        self.raw_text(text)
    }

    fn raw_text(&mut self, text: String) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        let current = self.current();
        if let Some(Node::Text(last)) = current.children.last_mut() {
            last.push_str(&text);
            return Ok(());
        }
        current.children.push(Node::Text(text));
        self.count()
    }

    fn start(&mut self, name: String, attrs: Vec<(String, String)>) -> Result<()> {
        self.count()?;
        let tag = name.as_str();
        if !HEAD.contains(&tag) && self.open("head").is_some() {
            self.close("head");
        }
        if CLOSES_P.contains(&tag) {
            self.close_in_scope("p", &[]);
        }
        match tag {
            "li" => self.close_in_scope("li", &["ul", "ol", "menu", "dir"]),
            "dt" | "dd" => {
                self.close_in_scope("dt", &["dl"]);
                self.close_in_scope("dd", &["dl"]);
            }
            "tr" => {
                self.close_in_scope("td", &["tr"]);
                self.close_in_scope("th", &["tr"]);
                self.close_in_scope("tr", &["tbody", "thead", "tfoot"]);
            }
            "td" | "th" => {
                self.close_in_scope("td", &["tr"]);
                self.close_in_scope("th", &["tr"]);
            }
            "tbody" | "thead" | "tfoot" => {
                for section in ["td", "th", "tr", "tbody", "thead", "tfoot"] {
                    self.close_in_scope(section, &[]);
                }
            }
            "a" => self.close_in_scope("a", &[]),
            _ if HEADINGS.contains(&tag) && HEADINGS.contains(&self.current().name.as_str()) => {
                self.pop();
            }
            _ => {}
        }
        let element = Element::new(name, attrs);
        if VOID.contains(&element.name.as_str()) {
            let block = BLOCKS.contains(&element.name.as_str());
            let current = self.current();
            current.has_block |= block;
            current.children.push(Node::Element(element));
            return Ok(());
        }
        let depth = u32::try_from(self.stack.len()).unwrap_or(u32::MAX);
        self.limits.check_data_depth(depth)?;
        self.stack.push(element);
        Ok(())
    }

    /// An end tag closes the innermost open element of its name, and every
    /// element opened after it; one with nothing to close is ignored.
    fn end(&mut self, name: &str) {
        if let Some(at) = self.open(name) {
            while self.stack.len() > at {
                self.pop();
            }
        }
    }

    /// Where `name` is open, searching from the innermost element.
    fn open(&self, name: &str) -> Option<usize> {
        (1..self.stack.len())
            .rev()
            .find(|&at| self.stack[at].name == name)
    }

    fn close(&mut self, name: &str) {
        self.end(name);
    }

    /// Closes `name` if it is open before a scope boundary or one of `stop`.
    fn close_in_scope(&mut self, name: &str, stop: &[&str]) {
        for at in (1..self.stack.len()).rev() {
            let open = self.stack[at].name.as_str();
            if open == name {
                while self.stack.len() > at {
                    self.pop();
                }
                return;
            }
            if SCOPE.contains(&open) || stop.contains(&open) {
                return;
            }
        }
    }

    fn pop(&mut self) {
        let element = self.stack.pop().expect("an open element");
        let parent = self.current();
        parent.has_block |= element.has_block || BLOCKS.contains(&element.name.as_str());
        parent.children.push(Node::Element(element));
    }
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C')
}

fn memchr(needle: u8, haystack: &[u8]) -> Option<usize> {
    haystack.iter().position(|&b| b == needle)
}

fn find_from(s: &str, from: usize, needle: &str) -> Option<usize> {
    s.get(from..)?.find(needle).map(|at| from + at)
}

/// A tag name from `at`, lower-cased, and where it ends.
fn tag_name(s: &str, at: usize) -> (String, usize) {
    let len = s[at..]
        .find(|c: char| is_space(c) || c == '/' || c == '>')
        .unwrap_or(s.len() - at);
    (s[at..at + len].to_ascii_lowercase(), at + len)
}

/// A start tag's name and attributes from just after its `<`, and where the
/// tag ends (past its `>`).
fn start_tag(s: &str, at: usize) -> (String, Vec<(String, String)>, usize) {
    let (name, mut pos) = tag_name(s, at);
    let bytes = s.as_bytes();
    let mut attrs: Vec<(String, String)> = Vec::new();
    loop {
        while pos < bytes.len() && (is_space(bytes[pos] as char) || bytes[pos] == b'/') {
            pos += 1;
        }
        if pos >= bytes.len() {
            return (name, attrs, s.len());
        }
        if bytes[pos] == b'>' {
            return (name, attrs, pos + 1);
        }
        let len = s[pos..]
            .find(|c: char| is_space(c) || c == '/' || c == '>' || c == '=')
            .unwrap_or(s.len() - pos)
            .max(1);
        let key = s[pos..pos + len].to_ascii_lowercase();
        pos += len;
        while pos < bytes.len() && is_space(bytes[pos] as char) {
            pos += 1;
        }
        let mut value = String::new();
        if bytes.get(pos) == Some(&b'=') {
            pos += 1;
            while pos < bytes.len() && is_space(bytes[pos] as char) {
                pos += 1;
            }
            match bytes.get(pos) {
                Some(&quote @ (b'"' | b'\'')) => {
                    let end = find_from(s, pos + 1, if quote == b'"' { "\"" } else { "'" })
                        .unwrap_or(s.len());
                    value = decode_references(&s[pos + 1..end]);
                    pos = (end + 1).min(s.len());
                }
                _ => {
                    let len = s[pos..]
                        .find(|c: char| is_space(c) || c == '>')
                        .unwrap_or(s.len() - pos);
                    value = decode_references(&s[pos..pos + len]);
                    pos += len;
                }
            }
        }
        // The first of two same-named attributes wins, as in browsers.
        if !attrs.iter().any(|(k, _)| *k == key) {
            attrs.push((key, value));
        }
    }
}

/// Where the end tag of raw-text element `name` starts, or the end of input.
fn find_end_tag(s: &str, from: usize, name: &str) -> usize {
    let bytes = s.as_bytes();
    let mut pos = from;
    while let Some(at) = find_from(s, pos, "</") {
        let after = at + 2 + name.len();
        if s.get(at + 2..after)
            .is_some_and(|tag| tag.eq_ignore_ascii_case(name))
            && bytes
                .get(after)
                .is_none_or(|&b| is_space(b as char) || b == b'/' || b == b'>')
        {
            return at;
        }
        pos = at + 2;
    }
    s.len()
}

/// `s` with its character references replaced; an unknown one stays as is.
fn decode_references(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        match entities::decode(&rest[at..]) {
            Some((text, len)) => {
                out.push_str(&text);
                rest = &rest[at + len..];
            }
            None => {
                out.push('&');
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}
