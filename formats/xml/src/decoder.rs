//! XML decoder: a non-validating XML 1.0 parser with an explicit element
//! stack, mapped to `Value` by the Midas XML convention (see the crate docs).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use midas_core::{DecodeContext, Decoder, Error, Limits, Object, Result, Value};

use crate::chars::{is_name_char, is_name_start, is_space, is_xml_char};

const BAD_DECL: &str = "xml: bad XML declaration";

/// Decodes well-formed XML 1.0 in UTF-8 into `Object::Data`, by the Midas XML
/// convention.
///
/// Errors:
/// - core's `check_input_len`, `check_data_depth` (per element nesting, the
///   root being 1) and `check_data_nodes` (per value created) ones;
/// - `UnsupportedFeature`: `"xml: non-UTF-8 encoding"` (a UTF-16 BOM, or a
///   declared encoding other than UTF-8), `"xml: version other than 1.0"`,
///   `"xml: DOCTYPE"`;
/// - `Corrupt("xml: ...")` for anything not well-formed.
#[derive(Debug, Default, Clone, Copy)]
pub struct XmlDecoder;

impl Decoder for XmlDecoder {
    fn decode(&self, input: &[u8], ctx: &DecodeContext<'_>) -> Result<Object> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        if input.starts_with(&[0xFF, 0xFE]) || input.starts_with(&[0xFE, 0xFF]) {
            return Err(Error::UnsupportedFeature("xml: non-UTF-8 encoding"));
        }
        let input = input.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(input);
        let input = normalize_newlines(input);
        match std::str::from_utf8(&input) {
            Ok(text) => Parser::new(text, limits).document().map(Object::Data),
            Err(err) => {
                // A declared non-UTF-8 encoding explains the bad bytes better.
                let valid = std::str::from_utf8(&input[..err.valid_up_to()]).unwrap_or_default();
                Parser::new(valid, limits).xml_decl()?;
                Err(Error::Corrupt("xml: invalid UTF-8"))
            }
        }
    }
}

/// XML 1.0 §2.11: CRLF and a lone CR become LF, before parsing.
fn normalize_newlines(input: &[u8]) -> Cow<'_, [u8]> {
    if !input.contains(&b'\r') {
        return Cow::Borrowed(input);
    }
    let crlf_tail = |at: usize| at > 0 && input[at] == b'\n' && input[at - 1] == b'\r';
    Cow::Owned(
        (0..input.len())
            .filter(|&at| !crlf_tail(at))
            .map(|at| if input[at] == b'\r' { b'\n' } else { input[at] })
            .collect(),
    )
}

/// An open element.
struct Frame<'a> {
    name: &'a str,
    /// `("@name", String)` in document order.
    attrs: Vec<(String, Value)>,
    children: Vec<(&'a str, Value)>,
    text: String,
    /// Where the text since the last child element's start tag begins.
    segment: usize,
}

impl Frame<'_> {
    /// Drops the current text segment when it is whitespace only, and starts
    /// a new one.
    fn end_segment(&mut self) {
        if self.text[self.segment..].chars().all(is_space) {
            self.text.truncate(self.segment);
        }
        self.segment = self.text.len();
    }
}

struct Parser<'a> {
    text: &'a str,
    pos: usize,
    limits: &'a Limits,
    nodes: u64,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str, limits: &'a Limits) -> Self {
        Parser {
            text,
            pos: 0,
            limits,
            nodes: 0,
        }
    }

    fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        if found {
            self.pos += token.len();
        }
        found
    }

    fn expect(&mut self, token: &str, err: &'static str) -> Result<()> {
        if self.eat(token) {
            Ok(())
        } else {
            Err(Error::Corrupt(err))
        }
    }

    /// Skips `S`; true when there was any.
    fn skip_space(&mut self) -> bool {
        let start = self.pos;
        while self.peek().is_some_and(|b| is_space(char::from(b))) {
            self.pos += 1;
        }
        self.pos > start
    }

    /// The `Name` production.
    fn name(&mut self) -> Result<&'a str> {
        let rest = self.rest();
        let mut end = 0;
        for (at, c) in rest.char_indices() {
            let ok = if at == 0 {
                is_name_start(c)
            } else {
                is_name_char(c)
            };
            if !ok {
                break;
            }
            end = at + c.len_utf8();
        }
        if end == 0 {
            return Err(Error::Corrupt("xml: invalid name"));
        }
        self.pos += end;
        Ok(&rest[..end])
    }

    fn count_node(&mut self) -> Result<()> {
        self.nodes += 1;
        self.limits.check_data_nodes(self.nodes)
    }

    fn document(&mut self) -> Result<Value> {
        if !self.text.chars().all(is_xml_char) {
            return Err(Error::Corrupt("xml: invalid character"));
        }
        self.xml_decl()?;
        loop {
            self.skip_space();
            if self.misc()? {
                continue;
            }
            match self.peek() {
                Some(b'<') => break,
                None => return Err(Error::Corrupt("xml: no root element")),
                Some(_) => return Err(Error::Corrupt("xml: content outside the root element")),
            }
        }
        self.count_node()?;
        let root = self.element()?;
        loop {
            self.skip_space();
            if self.misc()? {
                continue;
            }
            match self.peek() {
                None => return Ok(Value::Map(vec![root])),
                Some(b'<') => return Err(Error::Corrupt("xml: more than one root element")),
                Some(_) => return Err(Error::Corrupt("xml: content outside the root element")),
            }
        }
    }

    /// The XML declaration, if the input starts with one: version 1.0, and
    /// an encoding, if any, of UTF-8.
    fn xml_decl(&mut self) -> Result<()> {
        let rest = self.rest().as_bytes();
        if !rest.starts_with(b"<?xml")
            || !rest
                .get(5)
                .is_some_and(|&b| b == b'?' || is_space(char::from(b)))
        {
            return Ok(());
        }
        self.pos += 5;
        let version = self
            .pseudo_attr("version")?
            .ok_or(Error::Corrupt(BAD_DECL))?;
        if version != "1.0" {
            let digits = version.strip_prefix("1.").unwrap_or_default();
            return Err(
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    Error::UnsupportedFeature("xml: version other than 1.0")
                } else {
                    Error::Corrupt(BAD_DECL)
                },
            );
        }
        if let Some(encoding) = self.pseudo_attr("encoding")? {
            let mut bytes = encoding.bytes();
            let well_formed = bytes.next().is_some_and(|b| b.is_ascii_alphabetic())
                && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
            if !well_formed {
                return Err(Error::Corrupt(BAD_DECL));
            }
            if !encoding.eq_ignore_ascii_case("UTF-8") {
                return Err(Error::UnsupportedFeature("xml: non-UTF-8 encoding"));
            }
        }
        if let Some(standalone) = self.pseudo_attr("standalone")? {
            if standalone != "yes" && standalone != "no" {
                return Err(Error::Corrupt(BAD_DECL));
            }
        }
        self.skip_space();
        self.expect("?>", BAD_DECL)
    }

    /// `S name Eq quoted-value` of the XML declaration, or `None` (and the
    /// cursor unmoved) when `name` is not next.
    fn pseudo_attr(&mut self, name: &str) -> Result<Option<&'a str>> {
        let start = self.pos;
        if !self.skip_space() || !self.eat(name) {
            self.pos = start;
            return Ok(None);
        }
        self.skip_space();
        self.expect("=", BAD_DECL)?;
        self.skip_space();
        let quote = match self.peek() {
            Some(quote @ (b'"' | b'\'')) => quote,
            _ => return Err(Error::Corrupt(BAD_DECL)),
        };
        self.pos += 1;
        let len = self
            .rest()
            .bytes()
            .position(|b| b == quote)
            .ok_or(Error::Corrupt(BAD_DECL))?;
        let value = &self.rest()[..len];
        self.pos += len + 1;
        Ok(Some(value))
    }

    /// A comment or PI at the cursor, skipped: true when there was one.
    fn misc(&mut self) -> Result<bool> {
        if self.eat("<!--") {
            self.comment()?;
        } else if self.rest().starts_with("<!DOCTYPE") {
            return Err(Error::UnsupportedFeature("xml: DOCTYPE"));
        } else if self.eat("<?") {
            self.pi()?;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    /// After `<!--`.
    fn comment(&mut self) -> Result<()> {
        let rest = self.rest();
        let end = rest
            .find("--")
            .ok_or(Error::Corrupt("xml: unterminated comment"))?;
        if !rest[end..].starts_with("-->") {
            return Err(Error::Corrupt("xml: '--' in comment"));
        }
        self.pos += end + 3;
        Ok(())
    }

    /// After `<?`.
    fn pi(&mut self) -> Result<()> {
        let target = self.name()?;
        if target.eq_ignore_ascii_case("xml") {
            return Err(Error::Corrupt("xml: misplaced XML declaration"));
        }
        if self.eat("?>") {
            return Ok(());
        }
        if !self.skip_space() {
            return Err(Error::Corrupt("xml: bad processing instruction"));
        }
        let end = self
            .rest()
            .find("?>")
            .ok_or(Error::Corrupt("xml: unterminated processing instruction"))?;
        self.pos += end + 2;
        Ok(())
    }

    /// The root element, from its `<`, as `(name, content)`. Iterative: the
    /// open elements live in `stack`.
    fn element(&mut self) -> Result<(String, Value)> {
        let mut stack: Vec<Frame<'a>> = Vec::new();
        loop {
            // The cursor is at the `<` of a start tag.
            self.limits
                .check_data_depth(u32::try_from(stack.len() + 1).unwrap_or(u32::MAX))?;
            let (frame, empty) = self.start_tag()?;
            let mut closed = if empty {
                Some(frame)
            } else {
                stack.push(frame);
                None
            };
            loop {
                if let Some(frame) = closed.take() {
                    let name = frame.name;
                    let value = self.finish(frame)?;
                    match stack.last_mut() {
                        Some(parent) => parent.children.push((name, value)),
                        None => return Ok((name.to_owned(), value)),
                    }
                }
                let Some(top) = stack.last_mut() else {
                    return Err(Error::Corrupt("xml: unclosed element"));
                };
                if self.eat("</") {
                    let name = self.name()?;
                    self.skip_space();
                    self.expect(">", "xml: malformed end tag")?;
                    if name != top.name {
                        return Err(Error::Corrupt("xml: mismatched end tag"));
                    }
                    closed = stack.pop();
                } else if self.eat("<!--") {
                    self.comment()?;
                } else if self.eat("<![CDATA[") {
                    let rest = self.rest();
                    let end = rest
                        .find("]]>")
                        .ok_or(Error::Corrupt("xml: unterminated CDATA section"))?;
                    top.text.push_str(&rest[..end]);
                    self.pos += end + 3;
                } else if self.rest().starts_with("<!DOCTYPE") {
                    return Err(Error::UnsupportedFeature("xml: DOCTYPE"));
                } else if self.rest().starts_with("<!") {
                    return Err(Error::Corrupt("xml: invalid markup"));
                } else if self.eat("<?") {
                    self.pi()?;
                } else if self.peek() == Some(b'<') {
                    top.end_segment();
                    break;
                } else if self.eat("&") {
                    self.reference(&mut top.text)?;
                } else if self.peek().is_none() {
                    return Err(Error::Corrupt("xml: unclosed element"));
                } else {
                    let rest = self.rest();
                    let len = rest.find(['<', '&']).unwrap_or(rest.len());
                    let chunk = &rest[..len];
                    if chunk.contains("]]>") {
                        return Err(Error::Corrupt("xml: ']]>' in text"));
                    }
                    top.text.push_str(chunk);
                    self.pos += len;
                }
            }
        }
    }

    /// A start tag from its `<`: the element's frame, and whether it was an
    /// empty-element tag (`/>`).
    fn start_tag(&mut self) -> Result<(Frame<'a>, bool)> {
        const MALFORMED: Error = Error::Corrupt("xml: malformed start tag");
        self.pos += 1;
        let name = self.name()?;
        self.count_node()?;
        let mut frame = Frame {
            name,
            attrs: Vec::new(),
            children: Vec::new(),
            text: String::new(),
            segment: 0,
        };
        let mut seen = HashSet::new();
        loop {
            let spaced = self.skip_space();
            if self.eat("/>") {
                return Ok((frame, true));
            }
            if self.eat(">") {
                return Ok((frame, false));
            }
            if !spaced {
                return Err(MALFORMED);
            }
            let attr = self.name()?;
            self.skip_space();
            if !self.eat("=") {
                return Err(MALFORMED);
            }
            self.skip_space();
            let value = self.attr_value()?;
            if !seen.insert(attr) {
                return Err(Error::Corrupt("xml: duplicate attribute"));
            }
            self.count_node()?;
            frame.attrs.push((format!("@{attr}"), Value::String(value)));
        }
    }

    /// A quoted attribute value, normalized per XML 1.0 §3.3.3 for CDATA
    /// attributes: references are replaced, and literal whitespace becomes a
    /// space.
    fn attr_value(&mut self) -> Result<String> {
        let quote = match self.peek() {
            Some(quote @ (b'"' | b'\'')) => quote,
            _ => return Err(Error::Corrupt("xml: unquoted attribute value")),
        };
        self.pos += 1;
        let mut value = String::new();
        loop {
            let rest = self.rest();
            let len = rest
                .bytes()
                .position(|b| b == quote || matches!(b, b'<' | b'&' | b'\t' | b'\n' | b'\r'))
                .ok_or(Error::Corrupt("xml: unterminated attribute value"))?;
            value.push_str(&rest[..len]);
            self.pos += len + 1;
            match rest.as_bytes()[len] {
                b'<' => return Err(Error::Corrupt("xml: '<' in attribute value")),
                b'&' => self.reference(&mut value)?,
                b if b == quote => return Ok(value),
                _ => value.push(' '),
            }
        }
    }

    /// After `&`: a character reference or one of the five predefined
    /// entities, appended to `out`.
    fn reference(&mut self, out: &mut String) -> Result<()> {
        if self.eat("#") {
            const BAD_REF: Error = Error::Corrupt("xml: bad character reference");
            let radix = if self.eat("x") { 16 } else { 10 };
            let rest = self.rest();
            let len = rest
                .bytes()
                .position(|b| !char::from(b).is_digit(radix))
                .unwrap_or(rest.len());
            let digits = &rest[..len];
            self.pos += len;
            if digits.is_empty() || !self.eat(";") {
                return Err(BAD_REF);
            }
            let c = u32::from_str_radix(digits, radix)
                .ok()
                .and_then(char::from_u32)
                .filter(|&c| is_xml_char(c))
                .ok_or(BAD_REF)?;
            out.push(c);
            return Ok(());
        }
        const BAD_ENTITY: Error = Error::Corrupt("xml: bad entity reference");
        let name = self.name().map_err(|_| BAD_ENTITY)?;
        if !self.eat(";") {
            return Err(BAD_ENTITY);
        }
        out.push(match name {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "apos" => '\'',
            "quot" => '"',
            _ => return Err(Error::Corrupt("xml: undefined entity")),
        });
        Ok(())
    }

    /// A closed element's content, by the Midas XML convention.
    fn finish(&mut self, mut frame: Frame<'a>) -> Result<Value> {
        if frame.attrs.is_empty() && frame.children.is_empty() {
            return Ok(Value::String(frame.text));
        }
        let text = if frame.children.is_empty() {
            std::mem::take(&mut frame.text)
        } else {
            frame.end_segment();
            frame.text.trim_matches(is_space).to_owned()
        };
        let mut map = frame.attrs;
        let mut index: HashMap<&str, usize> = HashMap::new();
        let mut groups: Vec<(&str, Vec<Value>)> = Vec::new();
        for (name, value) in frame.children {
            match index.get(name) {
                Some(&at) => groups[at].1.push(value),
                None => {
                    index.insert(name, groups.len());
                    groups.push((name, vec![value]));
                }
            }
        }
        for (name, mut values) in groups {
            let value = if values.len() == 1 {
                values.remove(0)
            } else {
                self.count_node()?;
                Value::Array(values)
            };
            map.push((name.to_owned(), value));
        }
        if !text.is_empty() {
            self.count_node()?;
            map.push(("#text".to_owned(), Value::String(text)));
        }
        Ok(Value::Map(map))
    }
}
