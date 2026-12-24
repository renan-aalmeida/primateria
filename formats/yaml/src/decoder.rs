//! YAML decoder: one recursive-descent pass over the text.
//!
//! Every value is counted against `max_data_nodes` as it is made, and an
//! alias by its anchor's full size before the copy is made, so an alias bomb
//! stops early. Every collection is checked against `max_data_depth` before
//! its children are parsed, so the recursion is bounded by that limit.

use std::collections::HashMap;

use primateria_core::text::{decode_text, InvalidText};
use primateria_core::{DecodeContext, Decoder, Error, Limits, Object, Result};

use crate::schema::resolve_plain;

/// Every value this module builds owns its strings.
type Value = primateria_core::Value<'static>;

/// Decodes one YAML document into `Object::Data`; the subset and its errors
/// are in the crate docs.
#[derive(Debug, Default, Clone, Copy)]
pub struct YamlDecoder;

impl Decoder for YamlDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let text = decode_text(input).map_err(|bad| {
            Error::Corrupt(match bad {
                InvalidText::Utf8 => "yaml: invalid UTF-8",
                InvalidText::Utf16 => "yaml: invalid UTF-16",
            })
        })?;
        let text = &*text;
        if text
            .bytes()
            .any(|b| (b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r')) || b == 0x7F)
        {
            return Err(Error::Corrupt("yaml: control character"));
        }
        Parser {
            text,
            src: text.as_bytes(),
            pos: 0,
            line_start: 0,
            limits,
            nodes: 0,
            built: 0,
            copied: 0,
            max_level: 0,
            anchors: HashMap::new(),
        }
        .document()
        .map(Object::Data)
    }
}

struct Parser<'a> {
    text: &'a str,
    src: &'a [u8],
    pos: usize,
    line_start: usize,
    limits: &'a Limits,
    /// Values counted against `max_data_nodes`: the tree and the anchor copies.
    nodes: u64,
    /// Values in the tree, to size an anchored node.
    built: u64,
    /// Bytes of text in the copies that anchors store and aliases make.
    copied: usize,
    /// Deepest collection level reached, to size an anchored node's height.
    max_level: u32,
    anchors: HashMap<&'a str, Anchor>,
}

struct Anchor {
    value: Value,
    nodes: u64,
    text: usize,
    height: u32,
}

/// A scalar where a key may be: its text after unquoting, and whether it was plain.
struct Scalar {
    text: String,
    plain: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Chomp {
    Strip,
    Clip,
    Keep,
}

fn scalar_value(scalar: Scalar) -> Result<Value> {
    if scalar.plain {
        resolve_plain(&scalar.text)
    } else {
        Ok(Value::String(scalar.text.into()))
    }
}

/// The bytes of the text in `value`, keys included.
fn text_len(value: &Value) -> usize {
    match value {
        Value::String(text) | Value::DateTime(text) => text.len(),
        Value::Array(items) => items.iter().map(text_len).sum(),
        Value::Map(entries) => entries.iter().map(|(k, v)| k.len() + text_len(v)).sum(),
        _ => 0,
    }
}

fn is_flow_indicator(byte: Option<u8>) -> bool {
    matches!(byte, Some(b',' | b'[' | b']' | b'{' | b'}'))
}

/// The one anchor of a node whose properties may sit on two lines.
fn one<'a>(first: Option<&'a str>, second: Option<&'a str>) -> Result<Option<&'a str>> {
    match (first, second) {
        (Some(_), Some(_)) => Err(Error::Corrupt("yaml: two anchors on a node")),
        _ => Ok(first.or(second)),
    }
}

fn unique(entries: &[(std::borrow::Cow<'static, str>, Value)]) -> Result<()> {
    let mut keys: Vec<&str> = entries.iter().map(|(key, _)| &**key).collect();
    keys.sort_unstable();
    if keys.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(Error::Corrupt("yaml: duplicate key"));
    }
    Ok(())
}

impl<'a> Parser<'a> {
    // ---- characters and lines

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn peek_at(&self, ahead: usize) -> Option<u8> {
        self.src.get(self.pos + ahead).copied()
    }

    fn col(&self) -> usize {
        self.pos - self.line_start
    }

    fn slice(&self, start: usize, end: usize) -> Result<&'a str> {
        self.text
            .get(start..end)
            .ok_or(Error::Corrupt("yaml: invalid UTF-8"))
    }

    /// Whitespace, a line break or the end, `ahead` bytes on.
    fn blank_at(&self, ahead: usize) -> bool {
        matches!(
            self.peek_at(ahead),
            None | Some(b' ' | b'\t' | b'\n' | b'\r')
        )
    }

    fn at_break(&self) -> bool {
        matches!(self.peek(), Some(b'\n' | b'\r'))
    }

    fn consume_break(&mut self) {
        let crlf = self.peek() == Some(b'\r') && self.peek_at(1) == Some(b'\n');
        self.pos += if crlf { 2 } else { 1 };
        self.line_start = self.pos;
    }

    fn skip_inline_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.pos += 1;
        }
    }

    fn skip_comment(&mut self) {
        while !matches!(self.peek(), None | Some(b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn at_marker(&self, marker: &[u8]) -> bool {
        self.col() == 0
            && self
                .src
                .get(self.pos..)
                .is_some_and(|rest| rest.starts_with(marker))
            && self.blank_at(3)
    }

    fn at_doc_marker(&self) -> bool {
        self.at_marker(b"---") || self.at_marker(b"...")
    }

    /// The indentation of the content line `pos` is on; -1 at the end or at
    /// a document marker, which close every block collection.
    fn cur_indent(&self) -> isize {
        if self.peek().is_none() || self.at_doc_marker() {
            -1
        } else {
            self.col() as isize
        }
    }

    fn at_seq_entry(&self) -> bool {
        self.peek() == Some(b'-') && self.blank_at(1)
    }

    fn at_value_indicator(&self) -> bool {
        self.peek() == Some(b':') && self.blank_at(1)
    }

    fn at_complex_key(&self) -> bool {
        matches!(self.peek(), Some(b'[' | b'{' | b'*'))
            || (self.peek() == Some(b'?') && self.blank_at(1))
    }

    /// From a point with only whitespace before it on its line, skips blank and
    /// comment lines to the first character of the next content line.
    fn skip_to_content(&mut self) -> Result<()> {
        loop {
            while self.peek() == Some(b' ') {
                self.pos += 1;
            }
            if self.peek() == Some(b'\t') {
                self.skip_inline_ws();
                if !matches!(self.peek(), None | Some(b'\n' | b'\r' | b'#')) {
                    return Err(Error::Corrupt("yaml: tab in indentation"));
                }
            }
            match self.peek() {
                Some(b'#') => self.skip_comment(),
                Some(b'\n' | b'\r') => self.consume_break(),
                _ => return Ok(()),
            }
        }
    }

    /// Ends a node's line: only whitespace and a comment may follow it.
    fn end_line(&mut self) -> Result<()> {
        self.skip_inline_ws();
        if self.peek() == Some(b'#') {
            self.skip_comment();
        }
        match self.peek() {
            None => Ok(()),
            Some(b'\n' | b'\r') => {
                self.consume_break();
                self.skip_to_content()
            }
            Some(_) => Err(Error::Corrupt("yaml: unexpected content after a node")),
        }
    }

    // ---- limits and anchors

    fn count(&mut self, nodes: u64) -> Result<()> {
        self.built = self.built.saturating_add(nodes);
        self.nodes = self.nodes.saturating_add(nodes);
        self.limits.check_data_nodes(self.nodes)
    }

    /// Counts the text of a copy, before it is made.
    fn count_text(&mut self, text: usize) -> Result<()> {
        self.copied = self.copied.saturating_add(text);
        if self.copied > self.limits.max_input_bytes {
            return Err(Error::LimitExceeded("yaml: repeated text"));
        }
        Ok(())
    }

    fn enter(&mut self, level: u32) -> Result<()> {
        self.limits.check_data_depth(level)?;
        self.max_level = self.max_level.max(level);
        Ok(())
    }

    /// Runs `parse` and, with an anchor, stores a copy of its value with its
    /// size and height. `depth` is the number of collections around the node.
    fn anchored(
        &mut self,
        anchor: Option<&'a str>,
        depth: u32,
        parse: impl FnOnce(&mut Self) -> Result<Value>,
    ) -> Result<Value> {
        let Some(name) = anchor else {
            return parse(self);
        };
        let (built, outer) = (self.built, self.max_level);
        self.max_level = depth;
        let value = parse(self)?;
        let height = self.max_level.saturating_sub(depth);
        self.max_level = self.max_level.max(outer);
        self.register(name, &value, self.built - built, height)?;
        Ok(value)
    }

    fn register(&mut self, name: &'a str, value: &Value, nodes: u64, height: u32) -> Result<()> {
        // The stored copy counts too, so nested anchors cannot multiply memory.
        self.nodes = self.nodes.saturating_add(nodes);
        self.limits.check_data_nodes(self.nodes)?;
        let text = text_len(value);
        self.count_text(text)?;
        let value = value.clone();
        self.anchors.insert(
            name,
            Anchor {
                value,
                nodes,
                text,
                height,
            },
        );
        Ok(())
    }

    /// Reads `&name` or `*name`: the name runs to whitespace or a flow indicator.
    fn anchor_name(&mut self) -> Result<&'a str> {
        self.pos += 1;
        let start = self.pos;
        while !self.blank_at(0) && !is_flow_indicator(self.peek()) {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(Error::Corrupt("yaml: empty anchor name"));
        }
        self.slice(start, self.pos)
    }

    fn alias(&mut self, depth: u32) -> Result<Value> {
        let name = self.anchor_name()?;
        let unknown = Error::Corrupt("yaml: unknown alias");
        let (nodes, text, height) = match self.anchors.get(name) {
            Some(anchor) => (anchor.nodes, anchor.text, anchor.height),
            None => return Err(unknown),
        };
        // Counted before the copy is made: an alias bomb stops here.
        self.count(nodes)?;
        self.count_text(text)?;
        if height > 0 {
            self.enter(depth.saturating_add(height))?;
        }
        self.anchors
            .get(name)
            .map(|anchor| anchor.value.clone())
            .ok_or(unknown)
    }

    /// Anchors and tags before a key or a flow node.
    fn props(&mut self, flow: bool) -> Result<Option<&'a str>> {
        let mut anchor = None;
        loop {
            match self.peek() {
                Some(b'&') if anchor.is_none() => anchor = Some(self.anchor_name()?),
                Some(b'!') => return Err(Error::UnsupportedFeature("yaml: tags")),
                _ => return Ok(anchor),
            }
            if flow {
                self.flow_ws()?;
            } else {
                self.skip_inline_ws();
            }
        }
    }

    /// The key text of `scalar`; an anchor on the key stores its scalar value.
    fn key(&mut self, scalar: Scalar, anchor: Option<&'a str>) -> Result<String> {
        if let Some(name) = anchor {
            let value = if scalar.plain {
                resolve_plain(&scalar.text)?
            } else {
                Value::String(scalar.text.clone().into())
            };
            self.register(name, &value, 1, 0)?;
        }
        Ok(scalar.text)
    }

    // ---- document

    fn document(&mut self) -> Result<Value> {
        self.skip_to_content()?;
        if self.col() == 0 && self.peek() == Some(b'%') {
            return Err(Error::UnsupportedFeature("yaml: directives"));
        }
        let value = if self.at_marker(b"---") {
            self.pos += 3;
            self.block_node(-1, false, 0)?
        } else if self.peek().is_none() || self.at_marker(b"...") {
            self.count(1)?;
            Value::Null
        } else {
            self.block_node(-1, false, 0)?
        };
        if self.at_marker(b"...") {
            self.pos += 3;
            self.end_line()?;
            if self.peek().is_none() {
                return Ok(value);
            }
            return Err(Error::UnsupportedFeature("yaml: multiple documents"));
        }
        match self.peek() {
            None => Ok(value),
            Some(_) if self.at_marker(b"---") => {
                Err(Error::UnsupportedFeature("yaml: multiple documents"))
            }
            Some(_) => Err(Error::Corrupt("yaml: unexpected content")),
        }
    }

    // ---- block context

    /// A node after an indicator (`:`, `-`, `---`) or at the start of the
    /// document. `parent` is the indentation of the enclosing collection;
    /// `map_value` allows a sequence at the key's own indentation. Leaves
    /// `pos` at the next content line.
    fn block_node(&mut self, parent: isize, map_value: bool, depth: u32) -> Result<Value> {
        let mut node_anchor = None; // on a line before the content
        let mut line_anchor = None; // on the content's own line
        let mut fresh = false; // the content starts its own line
        let mut col = self.col(); // where the content's line starts, anchor included
        loop {
            self.skip_inline_ws();
            if line_anchor.is_none() {
                col = self.col();
            }
            match self.peek() {
                None | Some(b'\n' | b'\r' | b'#') => {
                    if line_anchor.is_some() {
                        node_anchor = one(node_anchor, line_anchor.take())?;
                    }
                    self.end_line()?;
                    let indent = self.cur_indent();
                    let same_indent_seq = map_value && indent == parent && self.at_seq_entry();
                    if indent <= parent && !same_indent_seq {
                        return self.anchored(node_anchor, depth, |p| {
                            p.count(1)?;
                            Ok(Value::Null)
                        });
                    }
                    fresh = true;
                }
                Some(b'&') if line_anchor.is_none() => line_anchor = Some(self.anchor_name()?),
                Some(b'&') => return Err(Error::Corrupt("yaml: two anchors on a node")),
                Some(b'!') => return Err(Error::UnsupportedFeature("yaml: tags")),
                Some(_) => break,
            }
        }
        let compact_ok = fresh || !map_value;
        match self.peek() {
            Some(b'-') if self.blank_at(1) => {
                if !compact_ok {
                    return Err(Error::Corrupt("yaml: sequence entry not allowed here"));
                }
                let anchor = one(node_anchor, line_anchor)?;
                self.anchored(anchor, depth, |p| p.block_seq(p.col(), depth))
            }
            Some(b'?') if self.blank_at(1) => Err(Error::UnsupportedFeature("yaml: complex keys")),
            Some(b'|' | b'>') => {
                let anchor = one(node_anchor, line_anchor)?;
                self.anchored(anchor, depth, |p| {
                    let text = p.block_scalar(parent)?;
                    p.count(1)?;
                    Ok(Value::String(text.into()))
                })
            }
            Some(b'*') => {
                if node_anchor.is_some() || line_anchor.is_some() {
                    return Err(Error::Corrupt("yaml: anchor on an alias"));
                }
                let value = self.alias(depth)?;
                self.not_a_key()?;
                self.end_line()?;
                Ok(value)
            }
            Some(b'[' | b'{') => {
                let anchor = one(node_anchor, line_anchor)?;
                let value = self.anchored(anchor, depth, |p| p.flow_collection(depth))?;
                self.not_a_key()?;
                self.end_line()?;
                Ok(value)
            }
            _ => {
                let head = self.scalar(false)?;
                self.skip_inline_ws();
                if self.at_value_indicator() {
                    if !compact_ok {
                        return Err(Error::Corrupt("yaml: mapping not allowed here"));
                    }
                    self.pos += 1;
                    let key = self.key(head, line_anchor)?;
                    return self.anchored(node_anchor, depth, |p| p.block_mapping(col, key, depth));
                }
                let anchor = one(node_anchor, line_anchor)?;
                self.anchored(anchor, depth, |p| {
                    p.count(1)?;
                    let value = if head.plain {
                        let text = p.plain_more(head.text, parent, false)?;
                        resolve_plain(&text)?
                    } else {
                        Value::String(head.text.into())
                    };
                    p.end_line()?;
                    Ok(value)
                })
            }
        }
    }

    /// A flow collection or an alias used as a key.
    fn not_a_key(&mut self) -> Result<()> {
        self.skip_inline_ws();
        if self.at_value_indicator() {
            return Err(Error::UnsupportedFeature("yaml: complex keys"));
        }
        Ok(())
    }

    /// Entries at column `col`, the first key already read through its `:`.
    fn block_mapping(&mut self, col: usize, first: String, depth: u32) -> Result<Value> {
        let level = depth.saturating_add(1);
        self.enter(level)?;
        self.count(1)?;
        let indent = col as isize;
        let mut entries = Vec::new();
        let mut key = first;
        loop {
            let value = self.block_node(indent, true, level)?;
            entries.push((key.into(), value));
            let next = self.cur_indent();
            if next < indent {
                break;
            }
            if next > indent {
                return Err(Error::Corrupt("yaml: bad indentation"));
            }
            key = self.block_key()?;
        }
        unique(&entries)?;
        Ok(Value::Map(entries))
    }

    /// A key at the start of a mapping line, read through its `:`.
    fn block_key(&mut self) -> Result<String> {
        let anchor = self.props(false)?;
        if self.at_complex_key() {
            return Err(Error::UnsupportedFeature("yaml: complex keys"));
        }
        let head = self.scalar(false)?;
        self.skip_inline_ws();
        if !self.at_value_indicator() {
            return Err(Error::Corrupt("yaml: expected a mapping key"));
        }
        self.pos += 1;
        self.key(head, anchor)
    }

    /// Entries at column `col`, `pos` on the first `-`.
    fn block_seq(&mut self, col: usize, depth: u32) -> Result<Value> {
        let level = depth.saturating_add(1);
        self.enter(level)?;
        self.count(1)?;
        let indent = col as isize;
        let mut items = Vec::new();
        loop {
            self.pos += 1; // the '-'
            items.push(self.block_node(indent, false, level)?);
            let next = self.cur_indent();
            if next > indent {
                return Err(Error::Corrupt("yaml: bad indentation"));
            }
            if next < indent || !self.at_seq_entry() {
                break;
            }
        }
        Ok(Value::Array(items))
    }

    /// `|` or `>` with its header, through the content; leaves `pos` at the
    /// next content line.
    fn block_scalar(&mut self, parent: isize) -> Result<String> {
        let folded = self.peek() == Some(b'>');
        self.pos += 1;
        let (mut chomp, mut explicit) = (None, None);
        loop {
            match self.peek() {
                Some(b'-') if chomp.is_none() => chomp = Some(Chomp::Strip),
                Some(b'+') if chomp.is_none() => chomp = Some(Chomp::Keep),
                Some(digit @ b'1'..=b'9') if explicit.is_none() => {
                    explicit = Some(isize::from(digit - b'0'));
                }
                _ => break,
            }
            self.pos += 1;
        }
        let header = Error::Corrupt("yaml: invalid block scalar header");
        if !self.blank_at(0) {
            return Err(header);
        }
        self.skip_inline_ws();
        if self.peek() == Some(b'#') {
            self.skip_comment();
        }
        if self.at_break() {
            self.consume_break();
        } else if self.peek().is_some() {
            return Err(header);
        }
        let min = (parent + 1).max(0) as usize;
        let indent = match explicit {
            Some(m) => (parent + m).max(0) as usize,
            None => self.detect_indent(min)?,
        };
        let mut out = String::new();
        let mut breaks = self.read_breaks(indent);
        let mut line_break = false;
        while self.block_line(indent) {
            out.extend(std::iter::repeat_n('\n', breaks));
            let more_indented = matches!(self.peek(), Some(b' ' | b'\t'));
            let start = self.pos;
            self.skip_comment(); // to the end of the line
            out.push_str(self.slice(start, self.pos)?);
            line_break = self.at_break();
            if line_break {
                self.consume_break();
            }
            breaks = self.read_breaks(indent);
            if !self.block_line(indent) {
                break;
            }
            if folded && !more_indented && !matches!(self.peek(), Some(b' ' | b'\t')) {
                if breaks == 0 {
                    out.push(' ');
                }
            } else {
                out.push('\n');
            }
        }
        match chomp.unwrap_or(Chomp::Clip) {
            Chomp::Strip => {}
            Chomp::Clip => {
                if line_break {
                    out.push('\n');
                }
            }
            Chomp::Keep => {
                if line_break {
                    out.push('\n');
                }
                out.extend(std::iter::repeat_n('\n', breaks));
            }
        }
        self.skip_to_content()?;
        Ok(out)
    }

    /// A content line of a block scalar indented by `indent`.
    fn block_line(&self, indent: usize) -> bool {
        self.col() == indent && self.peek().is_some() && !self.at_doc_marker()
    }

    /// The first content line's indentation; with none at `min` or deeper,
    /// `min` or the deepest leading blank line, so the blank lines are read.
    fn detect_indent(&self, min: usize) -> Result<usize> {
        let (mut at, mut blank_max) = (self.pos, 0);
        loop {
            let start = at;
            while self.src.get(at) == Some(&b' ') {
                at += 1;
            }
            let spaces = at - start;
            match self.src.get(at) {
                Some(b'\n' | b'\r') => {
                    blank_max = blank_max.max(spaces);
                    at += 1;
                }
                Some(_) if spaces >= min => {
                    if blank_max > spaces {
                        return Err(Error::Corrupt("yaml: block scalar leading spaces"));
                    }
                    return Ok(spaces);
                }
                _ => return Ok(min.max(blank_max)),
            }
        }
    }

    /// Skips up to `indent` spaces on each line, counting the empty lines.
    fn read_breaks(&mut self, indent: usize) -> usize {
        let mut breaks = 0;
        loop {
            while self.col() < indent && self.peek() == Some(b' ') {
                self.pos += 1;
            }
            if !self.at_break() {
                return breaks;
            }
            self.consume_break();
            breaks += 1;
        }
    }

    // ---- scalars

    /// A quoted scalar, or a plain one: in block context only its first line,
    /// so the caller can still find a `:` after it; in flow context all of it.
    fn scalar(&mut self, flow: bool) -> Result<Scalar> {
        if matches!(self.peek(), Some(b'"' | b'\'')) {
            return Ok(Scalar {
                text: self.quoted()?,
                plain: false,
            });
        }
        if !self.plain_start(flow) {
            return Err(Error::Corrupt("yaml: unexpected character"));
        }
        let mut text = self.plain_line(flow)?.to_owned();
        if flow {
            text = self.plain_more(text, -1, true)?;
        }
        Ok(Scalar { text, plain: true })
    }

    fn plain_start(&self, flow: bool) -> bool {
        match self.peek() {
            None | Some(b' ' | b'\t' | b'\n' | b'\r') => false,
            Some(b'-' | b'?' | b':') => {
                !(self.blank_at(1) || (flow && is_flow_indicator(self.peek_at(1))))
            }
            Some(byte) => !b",[]{}#&*!|>'\"%@`".contains(&byte),
        }
    }

    /// One line of a plain scalar, trimmed. Stops at a line break, a ` #`
    /// comment, a value indicator `:`, and in flow context a flow indicator.
    fn plain_line(&mut self, flow: bool) -> Result<&'a str> {
        let start = self.pos;
        let mut end = start;
        loop {
            match self.peek() {
                None | Some(b'\n' | b'\r') => break,
                Some(b' ' | b'\t') => self.pos += 1,
                Some(b'#')
                    if self.pos > start && matches!(self.src[self.pos - 1], b' ' | b'\t') =>
                {
                    break
                }
                Some(b':') if self.blank_at(1) || (flow && is_flow_indicator(self.peek_at(1))) => {
                    break
                }
                Some(b',' | b'[' | b']' | b'{' | b'}') if flow => break,
                Some(_) => {
                    self.pos += 1;
                    end = self.pos;
                }
            }
        }
        self.slice(start, end)
    }

    /// Folds the continuation lines of a plain scalar into `text`: a single
    /// line break becomes a space, `n` empty lines become `n` newlines. Block
    /// lines must be indented past `parent`.
    fn plain_more(&mut self, mut text: String, parent: isize, flow: bool) -> Result<String> {
        loop {
            let (pos, line_start) = (self.pos, self.line_start);
            self.skip_inline_ws();
            if !self.at_break() {
                self.pos = pos;
                return Ok(text);
            }
            let mut breaks = 0;
            let indent = loop {
                self.consume_break();
                breaks += 1;
                while self.peek() == Some(b' ') {
                    self.pos += 1;
                }
                let indent = self.col() as isize;
                self.skip_inline_ws();
                if !self.at_break() {
                    break indent;
                }
            };
            let continues = match self.peek() {
                None | Some(b'#') => false,
                _ => !self.at_doc_marker() && (flow || indent > parent),
            };
            let line = if continues {
                self.plain_line(flow)?
            } else {
                ""
            };
            if line.is_empty() {
                (self.pos, self.line_start) = (pos, line_start);
                return Ok(text);
            }
            if !flow && self.at_value_indicator() {
                return Err(Error::Corrupt("yaml: mapping value in a plain scalar"));
            }
            if breaks == 1 {
                text.push(' ');
            } else {
                text.extend(std::iter::repeat_n('\n', breaks - 1));
            }
            text.push_str(line);
        }
    }

    /// A single- or double-quoted scalar, folded and unescaped.
    fn quoted(&mut self) -> Result<String> {
        let double = self.peek() == Some(b'"');
        self.pos += 1;
        let mut out = String::new();
        loop {
            let start = self.pos;
            while !matches!(
                self.peek(),
                None | Some(b' ' | b'\t' | b'\n' | b'\r' | b'\'' | b'"' | b'\\')
            ) {
                self.pos += 1;
            }
            out.push_str(self.slice(start, self.pos)?);
            match self.peek() {
                None => return Err(Error::Corrupt("yaml: unterminated quoted scalar")),
                Some(b'\'') if !double => {
                    if self.peek_at(1) != Some(b'\'') {
                        self.pos += 1;
                        return Ok(out);
                    }
                    out.push('\'');
                    self.pos += 2;
                }
                Some(b'"') if double => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some(b'\\') if double => self.escape(&mut out)?,
                Some(b' ' | b'\t') => {
                    let start = self.pos;
                    self.skip_inline_ws();
                    // Whitespace before a line break is folded away.
                    if !self.at_break() {
                        out.push_str(self.slice(start, self.pos)?);
                    }
                }
                Some(b'\n' | b'\r') => self.fold(&mut out, false)?,
                Some(byte) => {
                    out.push(char::from(byte));
                    self.pos += 1;
                }
            }
        }
    }

    /// At a line break in a quoted scalar: folds it and the empty lines after
    /// it, and drops the next line's leading whitespace.
    fn fold(&mut self, out: &mut String, escaped: bool) -> Result<()> {
        self.consume_break();
        let mut breaks = 0;
        loop {
            if self.at_doc_marker() {
                return Err(Error::Corrupt("yaml: document marker in a quoted scalar"));
            }
            self.skip_inline_ws();
            if !self.at_break() {
                break;
            }
            self.consume_break();
            breaks += 1;
        }
        if breaks == 0 && !escaped {
            out.push(' ');
        }
        out.extend(std::iter::repeat_n('\n', breaks));
        Ok(())
    }

    fn escape(&mut self, out: &mut String) -> Result<()> {
        let invalid = Error::Corrupt("yaml: invalid escape");
        let Some(escape) = self.peek_at(1) else {
            return Err(Error::Corrupt("yaml: unterminated quoted scalar"));
        };
        self.pos += 2;
        out.push(match escape {
            b'\n' | b'\r' => {
                self.pos -= 1;
                return self.fold(out, true);
            }
            b'0' => '\0',
            b'a' => '\x07',
            b'b' => '\x08',
            b't' | b'\t' => '\t',
            b'n' => '\n',
            b'v' => '\x0B',
            b'f' => '\x0C',
            b'r' => '\r',
            b'e' => '\x1B',
            b' ' => ' ',
            b'"' => '"',
            b'/' => '/',
            b'\\' => '\\',
            b'N' => '\u{85}',
            b'_' => '\u{A0}',
            b'L' => '\u{2028}',
            b'P' => '\u{2029}',
            b'x' => char::from_u32(self.hex(2)?).ok_or(invalid)?,
            b'U' => char::from_u32(self.hex(8)?).ok_or(invalid)?,
            b'u' => {
                let high = self.hex(4)?;
                let code = if (0xD800..0xDC00).contains(&high) {
                    // A JSON-style surrogate pair.
                    if self.peek() != Some(b'\\') || self.peek_at(1) != Some(b'u') {
                        return Err(Error::Corrupt("yaml: lone surrogate"));
                    }
                    self.pos += 2;
                    let low = self.hex(4)?;
                    if !(0xDC00..0xE000).contains(&low) {
                        return Err(Error::Corrupt("yaml: lone surrogate"));
                    }
                    0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00)
                } else {
                    high
                };
                char::from_u32(code).ok_or(Error::Corrupt("yaml: lone surrogate"))?
            }
            _ => return Err(invalid),
        });
        Ok(())
    }

    fn hex(&mut self, digits: usize) -> Result<u32> {
        const INVALID: Error = Error::Corrupt("yaml: invalid escape");
        let text = self.src.get(self.pos..self.pos + digits).ok_or(INVALID)?;
        let mut code = 0;
        for &byte in text {
            code = code * 16 + char::from(byte).to_digit(16).ok_or(INVALID)?;
        }
        self.pos += digits;
        Ok(code)
    }

    // ---- flow context

    /// Whitespace, line breaks and comments between flow tokens.
    fn flow_ws(&mut self) -> Result<()> {
        loop {
            match self.peek() {
                Some(b' ' | b'\t') => self.pos += 1,
                Some(b'\n' | b'\r') => {
                    self.consume_break();
                    if self.at_doc_marker() {
                        return Err(Error::Corrupt("yaml: document marker in a flow collection"));
                    }
                }
                Some(b'#') => self.skip_comment(),
                _ => return Ok(()),
            }
        }
    }

    fn flow_collection(&mut self, depth: u32) -> Result<Value> {
        let level = depth.saturating_add(1);
        self.enter(level)?;
        self.count(1)?;
        let seq = self.peek() == Some(b'[');
        self.pos += 1;
        if seq {
            self.flow_seq(level)
        } else {
            self.flow_map(level)
        }
    }

    fn flow_seq(&mut self, level: u32) -> Result<Value> {
        let mut items = Vec::new();
        loop {
            self.flow_ws()?;
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(Value::Array(items));
            }
            items.push(self.flow_node(level, true)?);
            self.flow_ws()?;
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Value::Array(items));
                }
                None => return Err(Error::Corrupt("yaml: unterminated flow collection")),
                Some(_) => return Err(Error::Corrupt("yaml: expected ',' or ']'")),
            }
        }
    }

    fn flow_map(&mut self, level: u32) -> Result<Value> {
        let mut entries = Vec::new();
        loop {
            self.flow_ws()?;
            if self.peek() == Some(b'}') {
                self.pos += 1;
                break;
            }
            let anchor = self.props(true)?;
            if self.at_complex_key() {
                return Err(Error::UnsupportedFeature("yaml: complex keys"));
            }
            let head = self.scalar(true)?;
            let key = self.key(head, anchor)?;
            self.flow_ws()?;
            let value = if self.peek() == Some(b':') {
                self.pos += 1;
                self.flow_value(level)?
            } else {
                self.count(1)?;
                Value::Null
            };
            entries.push((key.into(), value));
            self.flow_ws()?;
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                None => return Err(Error::Corrupt("yaml: unterminated flow collection")),
                Some(_) => return Err(Error::Corrupt("yaml: expected ',' or '}'")),
            }
        }
        unique(&entries)?;
        Ok(Value::Map(entries))
    }

    /// The value after a flow `:`; empty is null.
    fn flow_value(&mut self, depth: u32) -> Result<Value> {
        self.flow_ws()?;
        if matches!(self.peek(), Some(b',' | b']' | b'}')) {
            self.count(1)?;
            return Ok(Value::Null);
        }
        self.flow_node(depth, false)
    }

    /// A node in a flow collection. In a sequence (`pair_ok`), `k: v` is a
    /// single-pair map.
    fn flow_node(&mut self, depth: u32, pair_ok: bool) -> Result<Value> {
        let anchor = self.props(true)?;
        let value = match self.peek() {
            Some(b'[' | b'{') => self.anchored(anchor, depth, |p| p.flow_collection(depth))?,
            Some(b'*') => {
                if anchor.is_some() {
                    return Err(Error::Corrupt("yaml: anchor on an alias"));
                }
                self.alias(depth)?
            }
            Some(b'?') if self.blank_at(1) => {
                return Err(Error::UnsupportedFeature("yaml: complex keys"))
            }
            _ => {
                let head = self.scalar(true)?;
                if pair_ok {
                    self.flow_ws()?;
                    if self.peek() == Some(b':') {
                        self.pos += 1;
                        let level = depth.saturating_add(1);
                        self.enter(level)?;
                        self.count(1)?;
                        let key = self.key(head, anchor)?;
                        let value = self.flow_value(level)?;
                        return Ok(Value::Map(vec![(key.into(), value)]));
                    }
                }
                return self.anchored(anchor, depth, |p| {
                    p.count(1)?;
                    scalar_value(head)
                });
            }
        };
        if pair_ok {
            self.flow_ws()?;
            if self.peek() == Some(b':') {
                return Err(Error::UnsupportedFeature("yaml: complex keys"));
            }
        }
        Ok(value)
    }
}
