//! Block parsing (CommonMark sections 4 and 5), after commonmark.js. Each line
//! first continues the open blocks it can, then may start new ones, and what
//! is left goes to the deepest open block. Paragraph text is kept raw until
//! every line is read, so a link defined at the end can be used at the start.
//!
//! One extension: GitHub's tables. A paragraph's last line and a delimiter
//! row under it (`| --- | :-: |`, with at least one pipe) with as many cells
//! start a table, which takes every line up to a blank one or the start of
//! another block.

use primateria_core::{Align, Block, Document, Error, Limits, Result, Table};

use crate::inlines::{self, RefMap};

const CODE_INDENT: usize = 4;

#[derive(Clone, Copy)]
struct ListData {
    ordered: bool,
    /// The bullet (`*`, `+`, `-`) or the delimiter after the number (`.`, `)`).
    marker: u8,
    start: u64,
    marker_offset: usize,
    padding: usize,
}

#[derive(Clone, Copy)]
struct Fence {
    ch: u8,
    len: usize,
    offset: usize,
}

#[derive(Clone, Copy)]
enum Kind {
    Document,
    Quote,
    List {
        data: ListData,
        tight: bool,
    },
    Item(ListData),
    Paragraph,
    Heading(u8),
    ThematicBreak,
    /// `None` for an indented code block.
    Code(Option<Fence>),
    /// A table of this many columns; its content is the header line, then
    /// one line per row.
    Table(usize),
}

struct Node {
    kind: Kind,
    parent: usize,
    children: Vec<usize>,
    open: bool,
    content: String,
    /// The text after an opening fence, or a table's delimiter row.
    info: String,
    start_line: usize,
    end_line: usize,
    /// Quotes and lists around this node, itself included.
    depth: u32,
}

enum Continued {
    Yes,
    No,
    /// A closing fence used the whole line.
    LineDone,
}

enum Started {
    No,
    Container,
    Leaf,
}

struct Parser<'a> {
    nodes: Vec<Node>,
    tip: usize,
    old_tip: usize,
    last_matched: usize,
    all_closed: bool,
    line: &'a str,
    line_number: usize,
    offset: usize,
    column: usize,
    next_nonspace: usize,
    next_nonspace_column: usize,
    indent: usize,
    indented: bool,
    blank: bool,
    partially_consumed_tab: bool,
    refs: RefMap,
    max_depth: u32,
    /// A quote or list went past `max_depth`: parsing stops.
    too_deep: bool,
}

/// Parses CommonMark text. Container and inline nesting past
/// `max_data_depth` is `LimitExceeded("data depth")`, found as soon as a line
/// opens one container too many.
pub(crate) fn parse(text: &str, limits: &Limits) -> Result<Document> {
    let text = text.replace('\0', "\u{FFFD}");
    let mut parser = Parser {
        nodes: vec![Node::new(Kind::Document, 0, 0)],
        tip: 0,
        old_tip: 0,
        last_matched: 0,
        all_closed: true,
        line: "",
        line_number: 0,
        offset: 0,
        column: 0,
        next_nonspace: 0,
        next_nonspace_column: 0,
        indent: 0,
        indented: false,
        blank: false,
        partially_consumed_tab: false,
        refs: RefMap::new(),
        max_depth: limits.max_data_depth,
        too_deep: false,
    };
    for line in lines(&text) {
        parser.incorporate_line(line);
        if parser.too_deep {
            return Err(Error::LimitExceeded("data depth"));
        }
    }
    loop {
        let tip = parser.tip;
        parser.finalize(tip, parser.line_number);
        if tip == 0 {
            break;
        }
    }
    Ok(Document {
        blocks: parser.blocks(0, 0, limits)?,
    })
}

/// Lines without their endings: `\n`, `\r\n` or `\r`.
fn lines(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                out.push(&text[start..i]);
                i += 1;
                start = i;
            }
            b'\r' => {
                out.push(&text[start..i]);
                i += if bytes.get(i + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                start = i;
            }
            _ => i += 1,
        }
    }
    if start < bytes.len() {
        out.push(&text[start..]);
    }
    out
}

fn is_space_or_tab(byte: Option<u8>) -> bool {
    matches!(byte, Some(b' ' | b'\t'))
}

fn only_spaces_or_tabs(s: &str) -> bool {
    s.bytes().all(|b| b == b' ' || b == b'\t')
}

fn run_of(s: &str, ch: u8) -> usize {
    s.bytes().take_while(|&b| b == ch).count()
}

/// `#` to `######` then a space, a tab or the end: the level.
fn atx_level(s: &str) -> Option<u8> {
    let hashes = run_of(s, b'#');
    let ends = matches!(s.as_bytes().get(hashes), None | Some(b' ' | b'\t'));
    ((1..=6).contains(&hashes) && ends).then_some(hashes as u8)
}

/// An ATX heading's text without its optional closing `#` run.
fn strip_closing_hashes(s: &str) -> &str {
    let trimmed = s.trim_end_matches([' ', '\t']);
    let before = trimmed.trim_end_matches('#');
    if before.len() == trimmed.len() {
        s
    } else if only_spaces_or_tabs(before) {
        ""
    } else if before.ends_with([' ', '\t']) {
        before.trim_end_matches([' ', '\t'])
    } else {
        s
    }
}

/// Three or more backticks (with no backtick after them) or tildes.
fn opening_fence(s: &str) -> Option<(u8, usize)> {
    let ch = *s.as_bytes().first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let len = run_of(s, ch);
    (len >= 3 && (ch == b'~' || !s[len..].contains('`'))).then_some((ch, len))
}

/// A run of `=` (level 1) or `-` (level 2) with nothing but spaces after it.
fn setext_level(s: &str) -> Option<u8> {
    let ch = *s.as_bytes().first()?;
    let level = match ch {
        b'=' => 1,
        b'-' => 2,
        _ => return None,
    };
    only_spaces_or_tabs(&s[run_of(s, ch)..]).then_some(level)
}

/// A table row's cells, trimmed, split at pipes that no backslash escapes,
/// one leading and one trailing pipe dropped; `\|` becomes `|` in a cell, so
/// a code span can hold one.
fn cells(line: &str) -> Vec<String> {
    let line = line.trim_matches([' ', '\t']);
    let line = line.strip_prefix('|').unwrap_or(line);
    let mut out = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('|') => out.last_mut().expect("one cell").push('|'),
                Some(next) => out.last_mut().expect("one cell").extend(['\\', next]),
                None => out.last_mut().expect("one cell").push('\\'),
            },
            '|' => out.push(String::new()),
            c => out.last_mut().expect("one cell").push(c),
        }
    }
    // A trailing pipe ends the last cell instead of opening one.
    if out.len() > 1
        && out.last().is_some_and(|cell| cell.trim().is_empty())
        && line.trim_end().ends_with('|')
    {
        out.pop();
    }
    out.into_iter().map(|cell| cell.trim().to_owned()).collect()
}

/// A table's delimiter row (`| --- | :-: |`): each column's alignment. It needs a
/// pipe, so `---` under a paragraph stays a setext heading.
pub(crate) fn delimiter_row(s: &str) -> Option<Vec<Option<Align>>> {
    if !s.contains('|') {
        return None;
    }
    let align = |cell: String| {
        let left = cell.strip_prefix(':');
        let dashes = left.unwrap_or(&cell);
        let right = dashes.strip_suffix(':');
        let dashes = right.unwrap_or(dashes);
        if dashes.is_empty() || !dashes.bytes().all(|b| b == b'-') {
            return None;
        }
        Some(match (left, right) {
            (Some(_), Some(_)) => Some(Align::Center),
            (Some(_), None) => Some(Align::Left),
            (None, Some(_)) => Some(Align::Right),
            (None, None) => None,
        })
    };
    cells(s).into_iter().map(align).collect()
}

/// Three or more of one of `*`, `-`, `_`, with only spaces or tabs between.
fn is_thematic_break(s: &str) -> bool {
    let Some(&ch) = s.as_bytes().first() else {
        return false;
    };
    matches!(ch, b'*' | b'-' | b'_')
        && s.bytes().all(|b| b == ch || b == b' ' || b == b'\t')
        && s.bytes().filter(|&b| b == ch).count() >= 3
}

fn can_contain(parent: Kind, child: Kind) -> bool {
    match parent {
        Kind::Document | Kind::Quote | Kind::Item(_) => !matches!(child, Kind::Item(_)),
        Kind::List { .. } => matches!(child, Kind::Item(_)),
        _ => false,
    }
}

impl Node {
    fn new(kind: Kind, parent: usize, line: usize) -> Node {
        Node {
            kind,
            parent,
            children: Vec::new(),
            open: true,
            content: String::new(),
            info: String::new(),
            start_line: line,
            end_line: line,
            depth: 0,
        }
    }
}

impl<'a> Parser<'a> {
    fn peek(&self, at: usize) -> Option<u8> {
        self.line.as_bytes().get(at).copied()
    }

    fn find_next_nonspace(&mut self) {
        let bytes = self.line.as_bytes();
        let (mut i, mut cols) = (self.offset, self.column);
        while let Some(&c) = bytes.get(i) {
            match c {
                b' ' => cols += 1,
                b'\t' => cols += 4 - cols % 4,
                _ => break,
            }
            i += 1;
        }
        self.blank = i >= bytes.len();
        self.next_nonspace = i;
        self.next_nonspace_column = cols;
        self.indent = cols - self.column;
        self.indented = self.indent >= CODE_INDENT;
    }

    fn advance_next_nonspace(&mut self) {
        self.offset = self.next_nonspace;
        self.column = self.next_nonspace_column;
        self.partially_consumed_tab = false;
    }

    /// Moves `count` characters on, or `count` columns when `columns`, where a
    /// tab may be only partly used.
    fn advance_offset(&mut self, mut count: usize, columns: bool) {
        while count > 0 {
            let Some(c) = self.peek(self.offset) else {
                break;
            };
            if c == b'\t' {
                let to_tab = 4 - self.column % 4;
                if columns {
                    self.partially_consumed_tab = to_tab > count;
                    let used = to_tab.min(count);
                    self.column += used;
                    if !self.partially_consumed_tab {
                        self.offset += 1;
                    }
                    count -= used;
                } else {
                    self.partially_consumed_tab = false;
                    self.column += to_tab;
                    self.offset += 1;
                    count -= 1;
                }
            } else {
                self.partially_consumed_tab = false;
                self.offset += self.line[self.offset..]
                    .chars()
                    .next()
                    .map_or(1, char::len_utf8);
                self.column += 1;
                count -= 1;
            }
        }
    }

    fn add_line(&mut self) {
        let tip = self.tip;
        if self.partially_consumed_tab {
            self.offset += 1;
            let to_tab = 4 - self.column % 4;
            self.nodes[tip].content.push_str(&" ".repeat(to_tab));
        }
        let rest = &self.line[self.offset.min(self.line.len())..];
        self.nodes[tip].content.push_str(rest);
        self.nodes[tip].content.push('\n');
    }

    fn add_child(&mut self, kind: Kind) -> usize {
        while !can_contain(self.nodes[self.tip].kind, kind) {
            self.finalize(self.tip, self.line_number - 1);
        }
        let id = self.nodes.len();
        let mut node = Node::new(kind, self.tip, self.line_number);
        node.depth =
            self.nodes[self.tip].depth + u32::from(matches!(kind, Kind::Quote | Kind::List { .. }));
        self.too_deep |= node.depth > self.max_depth;
        self.nodes.push(node);
        self.nodes[self.tip].children.push(id);
        self.tip = id;
        id
    }

    fn close_unmatched_blocks(&mut self) {
        if !self.all_closed {
            while self.old_tip != self.last_matched {
                let parent = self.nodes[self.old_tip].parent;
                self.finalize(self.old_tip, self.line_number - 1);
                self.old_tip = parent;
            }
            self.all_closed = true;
        }
    }

    /// Strips link reference definitions from the start of a paragraph; its
    /// first line moves down past them.
    fn take_references(&mut self, id: usize) {
        while self.nodes[id].content.starts_with('[') {
            let used = inlines::parse_reference(&self.nodes[id].content, &mut self.refs);
            if used == 0 {
                break;
            }
            let node = &mut self.nodes[id];
            node.start_line += node.content[..used].matches('\n').count();
            node.content.drain(..used);
        }
    }

    fn finalize(&mut self, id: usize, line: usize) {
        let parent = self.nodes[id].parent;
        self.nodes[id].open = false;
        self.nodes[id].end_line = line;
        match self.nodes[id].kind {
            Kind::Paragraph => {
                // Only definitions can leave a paragraph blank.
                self.take_references(id);
                if self.nodes[id]
                    .content
                    .bytes()
                    .all(|b| b.is_ascii_whitespace())
                {
                    self.nodes[parent].children.retain(|&child| child != id);
                }
            }
            Kind::Code(Some(_)) => {
                let content = std::mem::take(&mut self.nodes[id].content);
                let (first, rest) = content.split_once('\n').unwrap_or((&content, ""));
                self.nodes[id].info = inlines::unescape(first.trim());
                self.nodes[id].content = rest.to_string();
            }
            Kind::Code(None) => {
                let content = std::mem::take(&mut self.nodes[id].content);
                let mut lines: Vec<&str> = content.split('\n').collect();
                while lines.last().is_some_and(|line| only_spaces_or_tabs(line)) {
                    lines.pop();
                }
                self.nodes[id].content = lines.join("\n") + "\n";
            }
            Kind::Item(_) => {
                let node = &self.nodes[id];
                let end = node
                    .children
                    .last()
                    .map_or(node.start_line, |&last| self.nodes[last].end_line);
                self.nodes[id].end_line = end;
            }
            Kind::List { data, .. } => {
                let tight = !self.has_blank_gap(id);
                let end = self.nodes[id]
                    .children
                    .last()
                    .map_or(line, |&last| self.nodes[last].end_line);
                self.nodes[id].kind = Kind::List { data, tight };
                self.nodes[id].end_line = end;
            }
            _ => {}
        }
        self.tip = parent;
    }

    /// A blank line between two items, or between two blocks of one item:
    /// the list is loose.
    fn has_blank_gap(&self, list: usize) -> bool {
        let gap =
            |pair: &[usize]| self.nodes[pair[0]].end_line + 1 != self.nodes[pair[1]].start_line;
        let items = &self.nodes[list].children;
        items.windows(2).any(gap)
            || items
                .iter()
                .any(|&item| self.nodes[item].children.windows(2).any(gap))
    }

    fn continue_block(&mut self, id: usize) -> Continued {
        match self.nodes[id].kind {
            Kind::Document | Kind::List { .. } => Continued::Yes,
            Kind::Quote => {
                if self.indented || self.peek(self.next_nonspace) != Some(b'>') {
                    return Continued::No;
                }
                self.advance_next_nonspace();
                self.advance_offset(1, false);
                if is_space_or_tab(self.peek(self.offset)) {
                    self.advance_offset(1, true);
                }
                Continued::Yes
            }
            Kind::Item(data) => {
                if self.blank {
                    if self.nodes[id].children.is_empty() {
                        return Continued::No;
                    }
                    self.advance_next_nonspace();
                } else if self.indent >= data.marker_offset + data.padding {
                    self.advance_offset(data.marker_offset + data.padding, true);
                } else {
                    return Continued::No;
                }
                Continued::Yes
            }
            Kind::Heading(_) | Kind::ThematicBreak => Continued::No,
            Kind::Code(Some(fence)) => {
                let rest = &self.line[self.next_nonspace..];
                let len = run_of(rest, fence.ch);
                if self.indent <= 3
                    && len >= 3
                    && len >= fence.len
                    && only_spaces_or_tabs(&rest[len..])
                {
                    self.finalize(id, self.line_number);
                    return Continued::LineDone;
                }
                let mut skip = fence.offset;
                while skip > 0 && is_space_or_tab(self.peek(self.offset)) {
                    self.advance_offset(1, true);
                    skip -= 1;
                }
                Continued::Yes
            }
            Kind::Code(None) => {
                if self.indent >= CODE_INDENT {
                    self.advance_offset(CODE_INDENT, true);
                } else if self.blank {
                    self.advance_next_nonspace();
                } else {
                    return Continued::No;
                }
                Continued::Yes
            }
            Kind::Paragraph | Kind::Table(_) => {
                if self.blank {
                    Continued::No
                } else {
                    Continued::Yes
                }
            }
        }
    }

    fn incorporate_line(&mut self, line: &'a str) {
        self.old_tip = self.tip;
        self.offset = 0;
        self.column = 0;
        self.blank = false;
        self.partially_consumed_tab = false;
        self.line_number += 1;
        self.line = line;

        let mut container = 0;
        while let Some(&last) = self.nodes[container].children.last() {
            if !self.nodes[last].open {
                break;
            }
            container = last;
            self.find_next_nonspace();
            match self.continue_block(container) {
                Continued::Yes => {}
                Continued::No => {
                    container = self.nodes[container].parent;
                    break;
                }
                Continued::LineDone => return,
            }
        }
        self.all_closed = container == self.old_tip;
        self.last_matched = container;

        let mut matched_leaf = matches!(self.nodes[container].kind, Kind::Code(_));
        while !matched_leaf {
            self.find_next_nonspace();
            let maybe_special = matches!(
                self.peek(self.next_nonspace),
                Some(
                    b'#' | b'`'
                        | b'~'
                        | b'*'
                        | b'+'
                        | b'_'
                        | b'='
                        | b'<'
                        | b'>'
                        | b'-'
                        | b'|'
                        | b':'
                        | b'0'..=b'9'
                )
            );
            if !self.indented && !maybe_special {
                self.advance_next_nonspace();
                break;
            }
            if self.too_deep {
                return;
            }
            match self.try_starts(container) {
                Started::No => {
                    self.advance_next_nonspace();
                    break;
                }
                Started::Container => container = self.tip,
                Started::Leaf => {
                    container = self.tip;
                    matched_leaf = true;
                }
            }
        }

        if !self.all_closed && !self.blank && matches!(self.nodes[self.tip].kind, Kind::Paragraph) {
            // A lazy continuation line.
            self.add_line();
        } else {
            self.close_unmatched_blocks();
            if matches!(self.nodes[container].kind, Kind::Code(_) | Kind::Paragraph)
                || matches!(self.nodes[container].kind, Kind::Table(_)) && self.offset < line.len()
            {
                self.add_line();
            } else if self.offset < line.len() && !self.blank {
                self.add_child(Kind::Paragraph);
                self.advance_next_nonspace();
                self.add_line();
            }
        }
    }

    fn try_starts(&mut self, container: usize) -> Started {
        let line = self.line;
        let rest = &line[self.next_nonspace..];
        if !self.indented {
            if rest.starts_with('>') {
                self.advance_next_nonspace();
                self.advance_offset(1, false);
                if is_space_or_tab(self.peek(self.offset)) {
                    self.advance_offset(1, true);
                }
                self.close_unmatched_blocks();
                self.add_child(Kind::Quote);
                return Started::Container;
            }
            if let Some(level) = atx_level(rest) {
                self.close_unmatched_blocks();
                let id = self.add_child(Kind::Heading(level));
                self.nodes[id].content = strip_closing_hashes(&rest[level as usize..]).to_string();
                self.offset = line.len();
                return Started::Leaf;
            }
            if let Some((ch, len)) = opening_fence(rest) {
                let offset = self.indent;
                self.close_unmatched_blocks();
                self.add_child(Kind::Code(Some(Fence { ch, len, offset })));
                self.advance_next_nonspace();
                self.advance_offset(len, false);
                return Started::Leaf;
            }
            if matches!(self.nodes[container].kind, Kind::Paragraph) {
                if let Some(columns) = delimiter_row(rest).map(|align| align.len()) {
                    self.take_references(container);
                    let content = &self.nodes[container].content;
                    let lines = content.strip_suffix('\n').unwrap_or(content);
                    let (before, header) = match lines.rsplit_once('\n') {
                        Some((before, header)) => (Some(before.to_owned()), header),
                        None => (None, lines),
                    };
                    if !lines.is_empty() && cells(header).len() == columns {
                        let header = format!("{header}\n");
                        self.close_unmatched_blocks();
                        if let Some(before) = before {
                            self.nodes[container].content = before + "\n";
                            self.finalize(container, self.line_number - 1);
                            self.add_child(Kind::Table(columns));
                        } else {
                            self.nodes[container].kind = Kind::Table(columns);
                            self.tip = container;
                        }
                        self.nodes[self.tip].content = header;
                        self.nodes[self.tip].info = rest.to_owned();
                        self.offset = line.len();
                        return Started::Leaf;
                    }
                }
                if let Some(level) = setext_level(rest) {
                    self.close_unmatched_blocks();
                    self.take_references(container);
                    if !self.nodes[container].content.is_empty() {
                        self.nodes[container].kind = Kind::Heading(level);
                        self.tip = container;
                        self.offset = line.len();
                        return Started::Leaf;
                    }
                }
            }
            if is_thematic_break(rest) {
                self.close_unmatched_blocks();
                self.add_child(Kind::ThematicBreak);
                self.offset = line.len();
                return Started::Leaf;
            }
        }
        let in_list = matches!(self.nodes[container].kind, Kind::List { .. });
        if !self.indented || in_list {
            if let Some(data) = self.list_marker(container) {
                self.close_unmatched_blocks();
                let continues = matches!(
                    self.nodes[self.tip].kind,
                    Kind::List { data: list, .. } if list.ordered == data.ordered && list.marker == data.marker
                );
                if !continues {
                    self.add_child(Kind::List { data, tight: true });
                }
                self.add_child(Kind::Item(data));
                return Started::Container;
            }
        }
        if self.indented && !matches!(self.nodes[self.tip].kind, Kind::Paragraph) && !self.blank {
            self.advance_offset(CODE_INDENT, true);
            self.close_unmatched_blocks();
            self.add_child(Kind::Code(None));
            return Started::Leaf;
        }
        Started::No
    }

    /// A list marker at the next non-space, with the cursor moved past it and
    /// the padding its content needs.
    fn list_marker(&mut self, container: usize) -> Option<ListData> {
        if self.indent >= CODE_INDENT {
            return None;
        }
        let rest = &self.line.as_bytes()[self.next_nonspace..];
        let in_paragraph = matches!(self.nodes[container].kind, Kind::Paragraph);
        let (ordered, marker, start, marker_len) = match *rest.first()? {
            c @ (b'*' | b'+' | b'-') => (false, c, 0, 1),
            c if c.is_ascii_digit() => {
                let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
                let delimiter = *rest.get(digits)?;
                if digits > 9 || !matches!(delimiter, b'.' | b')') {
                    return None;
                }
                let start: u64 = std::str::from_utf8(&rest[..digits]).ok()?.parse().ok()?;
                // Only a list starting at 1 may interrupt a paragraph.
                if in_paragraph && start != 1 {
                    return None;
                }
                (true, delimiter, start, digits + 1)
            }
            _ => return None,
        };
        if !matches!(rest.get(marker_len), None | Some(b' ' | b'\t')) {
            return None;
        }
        if in_paragraph && only_spaces_or_tabs(&self.line[self.next_nonspace + marker_len..]) {
            return None;
        }
        let marker_offset = self.indent;
        self.advance_next_nonspace();
        self.advance_offset(marker_len, true);
        let (spaces_column, spaces_offset) = (self.column, self.offset);
        loop {
            self.advance_offset(1, true);
            if !(self.column - spaces_column < 5 && is_space_or_tab(self.peek(self.offset))) {
                break;
            }
        }
        let blank_item = self.peek(self.offset).is_none();
        let spaces = self.column - spaces_column;
        let padding = if !(1..5).contains(&spaces) || blank_item {
            // Indented code or an empty first line: one space is the marker's.
            self.column = spaces_column;
            self.offset = spaces_offset;
            if is_space_or_tab(self.peek(self.offset)) {
                self.advance_offset(1, true);
            }
            marker_len + 1
        } else {
            marker_len + spaces
        };
        Some(ListData {
            ordered,
            marker,
            start,
            marker_offset,
            padding,
        })
    }

    /// A table's lines as IR: rows cut to `columns`, short rows kept short;
    /// a header of empty cells only means no header, which is how a table
    /// without one is written.
    fn table(&self, node: &Node, columns: usize, depth: u32, limits: &Limits) -> Result<Block> {
        let mut rows = Vec::new();
        for line in node.content.lines() {
            let row = cells(line)
                .into_iter()
                .take(columns)
                .map(|cell| inlines::parse(&cell, &self.refs, depth, limits))
                .collect::<Result<Vec<_>>>()?;
            rows.push(row);
        }
        let header = !rows[0].iter().all(Vec::is_empty);
        if !header {
            rows.remove(0);
        }
        let mut table = Table::new(header, rows);
        table.align = delimiter_row(&node.info).unwrap_or_default();
        while table.align.last() == Some(&None) {
            table.align.pop();
        }
        Ok(Block::Table(table))
    }

    /// The children of `id` as IR.
    fn blocks(&self, id: usize, depth: u32, limits: &Limits) -> Result<Vec<Block>> {
        let mut out = Vec::with_capacity(self.nodes[id].children.len());
        for &child in &self.nodes[id].children {
            let node = &self.nodes[child];
            out.push(match node.kind {
                Kind::Paragraph => {
                    Block::Paragraph(inlines::parse(&node.content, &self.refs, depth, limits)?)
                }
                Kind::Heading(level) => Block::Heading {
                    level,
                    content: inlines::parse(&node.content, &self.refs, depth, limits)?,
                },
                Kind::ThematicBreak => Block::ThematicBreak,
                Kind::Table(columns) => self.table(node, columns, depth, limits)?,
                Kind::Code(_) => Block::Code {
                    info: node.info.clone(),
                    text: node.content.clone(),
                },
                // Container depth was checked while parsing.
                Kind::Quote => Block::Quote(self.blocks(child, depth + 1, limits)?),
                Kind::List { data, tight } => {
                    let items = node
                        .children
                        .iter()
                        .map(|&item| self.blocks(item, depth + 1, limits))
                        .collect::<Result<_>>()?;
                    Block::List {
                        start: data.ordered.then_some(data.start),
                        tight,
                        items,
                    }
                }
                Kind::Document | Kind::Item(_) => continue,
            });
        }
        Ok(out)
    }
}
