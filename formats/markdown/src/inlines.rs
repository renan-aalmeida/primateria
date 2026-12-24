//! Inline parsing (CommonMark section 6), after commonmark.js: the nodes of
//! one paragraph live in an arena as a linked tree, and a delimiter stack
//! turns runs of `*` and `_` into emphasis once the text is read.

use std::collections::HashMap;

use primateria_core::{Inline, Limits, Result};

use primateria_core::entities;

pub(crate) struct Reference {
    pub url: String,
    pub title: String,
}

/// Link reference definitions by normalized label. The first one wins.
pub(crate) type RefMap = HashMap<String, Reference>;

/// Replaces backslash escapes and character references.
pub(crate) fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find(['\\', '&']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let bytes = rest.as_bytes();
        if bytes[0] == b'\\' {
            if bytes.get(1).is_some_and(u8::is_ascii_punctuation) {
                out.push(char::from(bytes[1]));
                rest = &rest[2..];
            } else {
                out.push('\\');
                rest = &rest[1..];
            }
        } else if let Some((text, len)) = entities::decode(rest) {
            out.push_str(&text);
            rest = &rest[len..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// A label with its brackets, as a map key: inner whitespace collapsed to one
/// space, trimmed, and case-folded the way commonmark.js does it.
fn normalize_label(label: &str) -> String {
    let inner = &label[1..label.len() - 1];
    let words: Vec<&str> = inner
        .split([' ', '\t', '\r', '\n'])
        .filter(|word| !word.is_empty())
        .collect();
    words.join(" ").to_lowercase().to_uppercase()
}

fn utf8_len(lead: u8) -> usize {
    match lead {
        0..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    }
}

/// A cursor over a paragraph's text, for the pieces links and reference
/// definitions share.
struct Scanner<'a> {
    s: &'a str,
    pos: usize,
}

impl Scanner<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.as_bytes().get(self.pos).copied()
    }

    fn skip_spaces(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.pos += 1;
        }
    }

    /// Spaces and tabs, with at most one line ending among them.
    fn spnl(&mut self) {
        self.skip_spaces();
        if self.peek() == Some(b'\n') {
            self.pos += 1;
            self.skip_spaces();
        }
    }

    /// The length of a link label at the cursor, brackets included; 0 if none.
    /// It does not move the cursor.
    fn link_label(&self) -> usize {
        let bytes = self.s.as_bytes();
        if bytes.get(self.pos) != Some(&b'[') {
            return 0;
        }
        let mut p = self.pos + 1;
        let mut chars = 0;
        loop {
            match bytes.get(p) {
                None | Some(b'[') => return 0,
                Some(b']') => return p + 1 - self.pos,
                Some(b'\\') => match bytes.get(p + 1) {
                    None => return 0,
                    Some(&next) => p += 1 + utf8_len(next),
                },
                Some(&lead) => p += utf8_len(lead),
            }
            chars += 1;
            if chars > 999 {
                return 0;
            }
        }
    }

    /// `<...>` or a run without spaces and with balanced parentheses, at most
    /// 32 deep as in cmark (so a failed link never scans the rest of the
    /// paragraph), unescaped. `None` leaves the cursor where it was.
    fn link_destination(&mut self) -> Option<String> {
        let bytes = self.s.as_bytes();
        if self.peek() == Some(b'<') {
            let mut p = self.pos + 1;
            loop {
                match bytes.get(p) {
                    Some(b'>') => {
                        let raw = &self.s[self.pos + 1..p];
                        self.pos = p + 1;
                        return Some(unescape(raw));
                    }
                    None | Some(b'<' | b'\n') => return None,
                    Some(b'\\') => match bytes.get(p + 1) {
                        None | Some(b'\n') => return None,
                        Some(_) => p += 2,
                    },
                    Some(_) => p += 1,
                }
            }
        }
        let start = self.pos;
        let mut p = start;
        let mut parens = 0usize;
        loop {
            match bytes.get(p) {
                Some(b'\\') if bytes.get(p + 1).is_some_and(u8::is_ascii_punctuation) => p += 2,
                Some(b'(') if parens < 32 => {
                    parens += 1;
                    p += 1;
                }
                Some(b'(') => return None,
                Some(b')') if parens > 0 => {
                    parens -= 1;
                    p += 1;
                }
                None | Some(b')') => break,
                Some(&c) if c <= b' ' || c == 0x7F => break,
                Some(_) => p += 1,
            }
        }
        if (p == start && bytes.get(p) != Some(&b')')) || parens != 0 {
            return None;
        }
        self.pos = p;
        Some(unescape(&self.s[start..p]))
    }

    /// `"..."`, `'...'` or `(...)`, unescaped. `None` leaves the cursor.
    fn link_title(&mut self) -> Option<String> {
        let bytes = self.s.as_bytes();
        let open = self.peek()?;
        let close = match open {
            b'"' | b'\'' => open,
            b'(' => b')',
            _ => return None,
        };
        let mut p = self.pos + 1;
        loop {
            match bytes.get(p) {
                None => return None,
                Some(b'\\') if p + 1 < bytes.len() => p += 2,
                Some(&c) if c == close => break,
                Some(b'(') if open == b'(' => return None,
                Some(_) => p += 1,
            }
        }
        let raw = &self.s[self.pos + 1..p];
        self.pos = p + 1;
        Some(unescape(raw))
    }

    /// Spaces and tabs, then a line ending or the end of the text.
    fn at_line_end(&mut self) -> bool {
        self.skip_spaces();
        match self.peek() {
            None => true,
            Some(b'\n') => {
                self.pos += 1;
                true
            }
            Some(_) => false,
        }
    }
}

/// A link reference definition at the start of `s`, added to `refs`: the bytes
/// it takes, or 0 when `s` does not start with one.
pub(crate) fn parse_reference(s: &str, refs: &mut RefMap) -> usize {
    let mut scan = Scanner { s, pos: 0 };
    let label_len = scan.link_label();
    if label_len == 0 || s.as_bytes().get(label_len) != Some(&b':') {
        return 0;
    }
    scan.pos = label_len + 1;
    scan.spnl();
    let Some(url) = scan.link_destination() else {
        return 0;
    };
    let before_title = scan.pos;
    scan.spnl();
    let mut title = None;
    if scan.pos != before_title {
        title = scan.link_title();
    }
    if title.is_none() {
        scan.pos = before_title;
    }
    let mut at_end = scan.at_line_end();
    if !at_end && title.is_some() {
        // A title followed by junk: the definition may still end at the URL.
        title = None;
        scan.pos = before_title;
        at_end = scan.at_line_end();
    }
    let label = normalize_label(&s[..label_len]);
    if !at_end || label.is_empty() {
        return 0;
    }
    refs.entry(label).or_insert(Reference {
        url,
        title: title.unwrap_or_default(),
    });
    scan.pos
}

enum Kind {
    Root,
    Text(String),
    Code(String),
    Emphasis,
    Strong,
    Link { url: String, title: String },
    Image { url: String, title: String },
    SoftBreak,
    HardBreak,
}

const NONE: usize = usize::MAX;

struct Node {
    kind: Kind,
    parent: usize,
    prev: Option<usize>,
    next: Option<usize>,
    first: Option<usize>,
    last: Option<usize>,
}

/// A run of `*` or `_` that may open or close emphasis.
struct Delimiter {
    ch: u8,
    count: usize,
    original: usize,
    node: usize,
    prev: Option<usize>,
    next: Option<usize>,
    can_open: bool,
    can_close: bool,
}

#[derive(Clone, Copy)]
struct Bracket {
    node: usize,
    prev_delimiter: Option<usize>,
    /// Where the `[` is in the text.
    index: usize,
    image: bool,
    active: bool,
    /// Another `[` opened after this one, so the label holds a bracket.
    bracket_after: bool,
}

struct Parser<'a> {
    s: &'a str,
    pos: usize,
    refs: &'a RefMap,
    nodes: Vec<Node>,
    delimiters: Vec<Delimiter>,
    top: Option<usize>,
    brackets: Vec<Bracket>,
}

fn is_punctuation(c: char) -> bool {
    // shortcut: any non-ASCII character that is neither alphanumeric nor
    // whitespace counts as punctuation (Unicode P and S), so combining marks
    // do too; a general-category table would fix that.
    c.is_ascii_punctuation() || (!c.is_ascii() && !c.is_alphanumeric() && !c.is_whitespace())
}

/// The inlines of a paragraph or heading. Nesting deeper than
/// `max_data_depth`, counting from `depth`, is `LimitExceeded("data depth")`.
pub(crate) fn parse(
    content: &str,
    refs: &RefMap,
    depth: u32,
    limits: &Limits,
) -> Result<Vec<Inline>> {
    let mut parser = Parser {
        s: content.trim_matches([' ', '\t', '\n']),
        pos: 0,
        refs,
        nodes: Vec::new(),
        delimiters: Vec::new(),
        top: None,
        brackets: Vec::new(),
    };
    parser.new_node(Kind::Root);
    parser.run();
    parser.collect(0, depth, limits)
}

impl Parser<'_> {
    fn new_node(&mut self, kind: Kind) -> usize {
        self.nodes.push(Node {
            kind,
            parent: NONE,
            prev: None,
            next: None,
            first: None,
            last: None,
        });
        self.nodes.len() - 1
    }

    fn append(&mut self, parent: usize, child: usize) {
        let last = self.nodes[parent].last;
        let node = &mut self.nodes[child];
        node.parent = parent;
        node.prev = last;
        node.next = None;
        match last {
            Some(last) => self.nodes[last].next = Some(child),
            None => self.nodes[parent].first = Some(child),
        }
        self.nodes[parent].last = Some(child);
    }

    fn unlink(&mut self, id: usize) {
        let Node {
            parent, prev, next, ..
        } = self.nodes[id];
        match prev {
            Some(prev) => self.nodes[prev].next = next,
            None if parent != NONE => self.nodes[parent].first = next,
            None => {}
        }
        match next {
            Some(next) => self.nodes[next].prev = prev,
            None if parent != NONE => self.nodes[parent].last = prev,
            None => {}
        }
        let node = &mut self.nodes[id];
        node.parent = NONE;
        node.prev = None;
        node.next = None;
    }

    fn insert_after(&mut self, id: usize, new: usize) {
        let next = self.nodes[id].next;
        let parent = self.nodes[id].parent;
        let node = &mut self.nodes[new];
        node.parent = parent;
        node.prev = Some(id);
        node.next = next;
        self.nodes[id].next = Some(new);
        match next {
            Some(next) => self.nodes[next].prev = Some(new),
            None => self.nodes[parent].last = Some(new),
        }
    }

    /// Appends a node to the paragraph.
    fn push(&mut self, kind: Kind) -> usize {
        let id = self.new_node(kind);
        self.append(0, id);
        id
    }

    fn text(&mut self, text: &str) -> usize {
        self.push(Kind::Text(text.to_string()))
    }

    fn peek(&self) -> Option<u8> {
        self.s.as_bytes().get(self.pos).copied()
    }

    fn run(&mut self) {
        while let Some(c) = self.peek() {
            match c {
                b'\n' => self.newline(),
                b'\\' => self.backslash(),
                b'`' => self.backticks(),
                b'*' | b'_' => self.delimiter_run(c),
                b'[' => self.open_bracket(false),
                b'!' if self.s.as_bytes().get(self.pos + 1) == Some(&b'[') => {
                    self.open_bracket(true)
                }
                b']' => self.close_bracket(),
                b'<' if self.autolink() => {}
                b'&' => self.entity(),
                b'!' | b'<' => {
                    self.text(if c == b'!' { "!" } else { "<" });
                    self.pos += 1;
                }
                _ => {
                    let s = self.s;
                    let rest = &s[self.pos..];
                    let len = rest
                        .find(['\n', '\\', '`', '*', '_', '[', ']', '!', '<', '&'])
                        .unwrap_or(rest.len());
                    self.text(&rest[..len]);
                    self.pos += len;
                }
            }
        }
        self.process_emphasis(None);
    }

    fn newline(&mut self) {
        self.pos += 1;
        let mut hard = false;
        if let Some(last) = self.nodes[0].last {
            if let Kind::Text(text) = &mut self.nodes[last].kind {
                if text.ends_with(' ') {
                    hard = text.ends_with("  ");
                    text.truncate(text.trim_end_matches(' ').len());
                }
            }
        }
        self.push(if hard {
            Kind::HardBreak
        } else {
            Kind::SoftBreak
        });
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.pos += 1;
        }
    }

    fn backslash(&mut self) {
        self.pos += 1;
        match self.peek() {
            Some(b'\n') => {
                self.pos += 1;
                self.push(Kind::HardBreak);
            }
            Some(c) if c.is_ascii_punctuation() => {
                self.pos += 1;
                self.push(Kind::Text(char::from(c).to_string()));
            }
            _ => {
                self.text("\\");
            }
        }
    }

    // shortcut: each opening run searches forward for a closer, so many runs
    // of different lengths cost runs × text (0.7 s for 400 runs in 80 KB, in a
    // debug build); cmark's table of run positions fixes it if that matters.
    fn backticks(&mut self) {
        let s = self.s;
        let bytes = s.as_bytes();
        let start = self.pos;
        let ticks = bytes[start..].iter().take_while(|&&b| b == b'`').count();
        let after = start + ticks;
        let mut p = after;
        while let Some(found) = s[p..].find('`') {
            let q = p + found;
            let run = bytes[q..].iter().take_while(|&&b| b == b'`').count();
            if run == ticks {
                let mut code = s[after..q].replace('\n', " ");
                if code.len() >= 2
                    && code.starts_with(' ')
                    && code.ends_with(' ')
                    && code.bytes().any(|b| b != b' ')
                {
                    code = code[1..code.len() - 1].to_string();
                }
                self.push(Kind::Code(code));
                self.pos = q + run;
                return;
            }
            p = q + run;
        }
        self.text(&s[start..after]);
        self.pos = after;
    }

    fn delimiter_run(&mut self, ch: u8) {
        let s = self.s;
        let start = self.pos;
        let count = s.as_bytes()[start..]
            .iter()
            .take_while(|&&b| b == ch)
            .count();
        let end = start + count;
        let before = s[..start].chars().next_back().unwrap_or('\n');
        let after = s[end..].chars().next().unwrap_or('\n');
        let (after_space, after_punct) = (after.is_whitespace(), is_punctuation(after));
        let (before_space, before_punct) = (before.is_whitespace(), is_punctuation(before));
        let left = !after_space && (!after_punct || before_space || before_punct);
        let right = !before_space && (!before_punct || after_space || after_punct);
        let (can_open, can_close) = if ch == b'_' {
            (
                left && (!right || before_punct),
                right && (!left || after_punct),
            )
        } else {
            (left, right)
        };
        self.pos = end;
        let node = self.text(&s[start..end]);
        if can_open || can_close {
            let id = self.delimiters.len();
            self.delimiters.push(Delimiter {
                ch,
                count,
                original: count,
                node,
                prev: self.top,
                next: None,
                can_open,
                can_close,
            });
            if let Some(top) = self.top {
                self.delimiters[top].next = Some(id);
            }
            self.top = Some(id);
        }
    }

    fn remove_delimiter(&mut self, id: usize) {
        let (prev, next) = (self.delimiters[id].prev, self.delimiters[id].next);
        if let Some(prev) = prev {
            self.delimiters[prev].next = next;
        }
        match next {
            Some(next) => self.delimiters[next].prev = prev,
            None => self.top = prev,
        }
    }

    /// Emphasis from the delimiters above `bottom` (CommonMark appendix A).
    fn process_emphasis(&mut self, bottom: Option<usize>) {
        // Lowest opener worth looking at, per closer kind: `_` or `*`, whether
        // the closer can open, and its length mod 3.
        let mut openers_bottom = [bottom; 12];
        let mut closer = self.top;
        while let Some(c) = closer {
            if self.delimiters[c].prev == bottom {
                break;
            }
            closer = self.delimiters[c].prev;
        }
        while let Some(c) = closer {
            if !self.delimiters[c].can_close {
                closer = self.delimiters[c].next;
                continue;
            }
            let (ch, closer_opens, closer_original) = {
                let d = &self.delimiters[c];
                (d.ch, d.can_open, d.original)
            };
            let slot =
                usize::from(ch == b'*') * 6 + usize::from(closer_opens) * 3 + closer_original % 3;
            let mut opener = self.delimiters[c].prev;
            let mut found = false;
            while let Some(o) = opener {
                if opener == bottom || opener == openers_bottom[slot] {
                    break;
                }
                let d = &self.delimiters[o];
                let odd = (closer_opens || d.can_close)
                    && closer_original % 3 != 0
                    && (d.original + closer_original) % 3 == 0;
                if d.ch == ch && d.can_open && !odd {
                    found = true;
                    break;
                }
                opener = d.prev;
            }
            if let (true, Some(o)) = (found, opener) {
                let used = if self.delimiters[c].count >= 2 && self.delimiters[o].count >= 2 {
                    2
                } else {
                    1
                };
                let (open_node, close_node) = (self.delimiters[o].node, self.delimiters[c].node);
                self.delimiters[o].count -= used;
                self.delimiters[c].count -= used;
                for node in [open_node, close_node] {
                    if let Kind::Text(text) = &mut self.nodes[node].kind {
                        text.truncate(text.len() - used);
                    }
                }
                let emphasis = self.new_node(if used == 1 {
                    Kind::Emphasis
                } else {
                    Kind::Strong
                });
                let mut tmp = self.nodes[open_node].next;
                while let Some(t) = tmp {
                    if t == close_node {
                        break;
                    }
                    tmp = self.nodes[t].next;
                    self.unlink(t);
                    self.append(emphasis, t);
                }
                self.insert_after(open_node, emphasis);
                // Delimiters between the two can no longer match.
                if self.delimiters[o].next != Some(c) {
                    self.delimiters[o].next = Some(c);
                    self.delimiters[c].prev = Some(o);
                }
                if self.delimiters[o].count == 0 {
                    self.unlink(open_node);
                    self.remove_delimiter(o);
                }
                if self.delimiters[c].count == 0 {
                    self.unlink(close_node);
                    let next = self.delimiters[c].next;
                    self.remove_delimiter(c);
                    closer = next;
                }
            } else {
                openers_bottom[slot] = self.delimiters[c].prev;
                closer = self.delimiters[c].next;
                if !closer_opens {
                    self.remove_delimiter(c);
                }
            }
        }
        while self.top.is_some() && self.top != bottom {
            let top = self.top.unwrap_or(NONE);
            self.remove_delimiter(top);
        }
    }

    fn open_bracket(&mut self, image: bool) {
        let index = if image { self.pos + 1 } else { self.pos };
        self.pos = index + 1;
        let node = self.text(if image { "![" } else { "[" });
        if let Some(last) = self.brackets.last_mut() {
            last.bracket_after = true;
        }
        self.brackets.push(Bracket {
            node,
            prev_delimiter: self.top,
            index,
            image,
            active: true,
            bracket_after: false,
        });
    }

    fn close_bracket(&mut self) {
        self.pos += 1;
        let after_bracket = self.pos;
        let Some(&opener) = self.brackets.last() else {
            self.text("]");
            return;
        };
        if !opener.active {
            self.text("]");
            self.brackets.pop();
            return;
        }
        let mut target = None;
        if self.peek() == Some(b'(') {
            let mut scan = Scanner {
                s: self.s,
                pos: self.pos + 1,
            };
            scan.spnl();
            if let Some(url) = scan.link_destination() {
                scan.spnl();
                let mut title = None;
                if self.s.as_bytes()[scan.pos - 1].is_ascii_whitespace() {
                    title = scan.link_title();
                }
                scan.spnl();
                if scan.peek() == Some(b')') {
                    self.pos = scan.pos + 1;
                    target = Some((url, title.unwrap_or_default()));
                }
            }
        }
        if target.is_none() {
            let scan = Scanner {
                s: self.s,
                pos: self.pos,
            };
            let len = scan.link_label();
            let label = if len > 2 {
                Some(&self.s[self.pos..self.pos + len])
            } else if !opener.bracket_after {
                // `[foo][]` and `[foo]` use the link text as the label.
                Some(&self.s[opener.index..after_bracket])
            } else {
                None
            };
            if let Some(found) = label.and_then(|label| self.refs.get(&normalize_label(label))) {
                target = Some((found.url.clone(), found.title.clone()));
                self.pos += len;
            }
        }
        let Some((url, title)) = target else {
            self.brackets.pop();
            self.pos = after_bracket;
            self.text("]");
            return;
        };
        let link = self.new_node(if opener.image {
            Kind::Image { url, title }
        } else {
            Kind::Link { url, title }
        });
        let mut tmp = self.nodes[opener.node].next;
        while let Some(t) = tmp {
            tmp = self.nodes[t].next;
            self.unlink(t);
            self.append(link, t);
        }
        self.append(0, link);
        self.process_emphasis(opener.prev_delimiter);
        self.brackets.pop();
        self.unlink(opener.node);
        if !opener.image {
            // No links inside links.
            for bracket in &mut self.brackets {
                if !bracket.image {
                    bracket.active = false;
                }
            }
        }
    }

    /// `<scheme:...>` or `<user@host>`; false when neither is at the cursor.
    fn autolink(&mut self) -> bool {
        let s = self.s;
        let rest = &s[self.pos..];
        let Some(end) = rest.find('>') else {
            return false;
        };
        let inner = &rest[1..end];
        let url = if is_uri(inner) {
            inner.to_string()
        } else if is_email(inner) {
            format!("mailto:{inner}")
        } else {
            return false;
        };
        let link = self.push(Kind::Link {
            url,
            title: String::new(),
        });
        let text = self.new_node(Kind::Text(inner.to_string()));
        self.append(link, text);
        self.pos += end + 1;
        true
    }

    fn entity(&mut self) {
        match entities::decode(&self.s[self.pos..]) {
            Some((text, len)) => {
                self.push(Kind::Text(text));
                self.pos += len;
            }
            None => {
                self.text("&");
                self.pos += 1;
            }
        }
    }

    /// The children of `parent` as IR, adjacent text merged.
    fn collect(&self, parent: usize, depth: u32, limits: &Limits) -> Result<Vec<Inline>> {
        let mut out: Vec<Inline> = Vec::new();
        let mut child = self.nodes[parent].first;
        while let Some(id) = child {
            child = self.nodes[id].next;
            let nested = || -> Result<Vec<Inline>> {
                limits.check_data_depth(depth + 1)?;
                self.collect(id, depth + 1, limits)
            };
            let inline = match &self.nodes[id].kind {
                Kind::Text(text) => {
                    if let Some(Inline::Text(prev)) = out.last_mut() {
                        prev.push_str(text);
                        continue;
                    }
                    if text.is_empty() {
                        continue;
                    }
                    Inline::Text(text.clone())
                }
                Kind::Code(code) => Inline::Code(code.clone()),
                Kind::Emphasis => Inline::Emphasis(nested()?),
                Kind::Strong => Inline::Strong(nested()?),
                Kind::Link { url, title } => Inline::Link {
                    url: url.clone(),
                    title: title.clone(),
                    content: nested()?,
                },
                Kind::Image { url, title } => Inline::Image {
                    url: url.clone(),
                    title: title.clone(),
                    alt: nested()?,
                    width: None,
                    height: None,
                },
                Kind::SoftBreak => Inline::SoftBreak,
                Kind::HardBreak => Inline::HardBreak,
                Kind::Root => continue,
            };
            out.push(inline);
        }
        Ok(out)
    }
}

/// `scheme:rest`: a 2 to 32 character scheme, then no spaces, controls or `<`.
fn is_uri(s: &str) -> bool {
    let Some(colon) = s.find(':') else {
        return false;
    };
    let scheme = &s.as_bytes()[..colon];
    (2..=32).contains(&scheme.len())
        && scheme[0].is_ascii_alphabetic()
        && scheme
            .iter()
            .all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'+' | b'-'))
        && s[colon + 1..].bytes().all(|c| c > b' ' && c != b'<')
}

/// The HTML5 e-mail address grammar CommonMark uses.
fn is_email(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && local
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&c))
        && domain.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inlines(s: &str) -> Vec<Inline> {
        parse(s, &RefMap::new(), 0, &Limits::default()).unwrap()
    }

    fn text(s: &str) -> Inline {
        Inline::Text(s.into())
    }

    #[test]
    fn emphasis_strong_and_code() {
        assert_eq!(
            inlines("a *b* **c** `d`"),
            vec![
                text("a "),
                Inline::Emphasis(vec![text("b")]),
                text(" "),
                Inline::Strong(vec![text("c")]),
                text(" "),
                Inline::Code("d".into()),
            ]
        );
        assert_eq!(inlines("snake_case_name"), vec![text("snake_case_name")]);
    }

    #[test]
    fn inline_link_and_unmatched_bracket() {
        assert_eq!(
            inlines(r#"[a](/u "t") [b]"#),
            vec![
                Inline::Link {
                    url: "/u".into(),
                    title: "t".into(),
                    content: vec![text("a")],
                },
                text(" [b]"),
            ]
        );
    }

    #[test]
    fn reference_definitions() {
        let mut refs = RefMap::new();
        let used = parse_reference("[Foo Bar]:\n  <a b> 'T'\nrest", &mut refs);
        assert_eq!(used, "[Foo Bar]:\n  <a b> 'T'\n".len());
        let found = &refs["FOO BAR"];
        assert_eq!((found.url.as_str(), found.title.as_str()), ("a b", "T"));
        assert_eq!(parse_reference("[x]: /u 't' junk", &mut refs), 0);
        assert_eq!(parse_reference("[]: /u", &mut refs), 0);
    }

    #[test]
    fn breaks_and_escapes() {
        assert_eq!(
            inlines("a  \nb\\\nc\nd \\*"),
            vec![
                text("a"),
                Inline::HardBreak,
                text("b"),
                Inline::HardBreak,
                text("c"),
                Inline::SoftBreak,
                text("d *"),
            ]
        );
    }

    #[test]
    fn nesting_past_the_limit_is_refused() {
        let limits = Limits {
            max_data_depth: 3,
            ..Limits::default()
        };
        // Four levels: *a *b *c *d e* f* g* h*
        let deep = "*a *b *c *d e*f*g*h*";
        assert!(parse(deep, &RefMap::new(), 0, &Limits::default()).is_ok());
        let err = parse(deep, &RefMap::new(), 0, &limits).unwrap_err();
        assert!(matches!(
            err,
            primateria_core::Error::LimitExceeded("data depth")
        ));
    }
}
