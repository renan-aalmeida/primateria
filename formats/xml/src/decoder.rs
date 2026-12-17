//! XML decoder: a non-validating XML 1.0 parser with an explicit element
//! stack, mapped to `Value` by the Primateria XML convention (see the crate docs).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use primateria_core::text::decode_text;
use primateria_core::{DecodeContext, Decoder, Error, Limits, Object, Result, Value};

use crate::chars::{is_name_char, is_name_start, is_space, is_xml_char};

const BAD_DECL: &str = "xml: bad XML declaration";

/// Attribute and child names are looked up linearly among an element's first
/// `LINEAR`; past them a hash set or map keeps wide elements from going
/// quadratic.
const LINEAR: usize = 16;

/// Decodes well-formed XML 1.0 in UTF-8, or in UTF-16 with a BOM, into
/// `Object::Data`, by the Primateria XML convention.
///
/// Errors:
/// - core's `check_input_len`, `check_data_depth` (per element nesting, the
///   root being 1) and `check_data_nodes` (per value created) ones;
/// - `UnsupportedFeature`: `"xml: non-UTF-8 encoding"` (a declared encoding
///   other than UTF-8, or than UTF-16 after a UTF-16 BOM),
///   `"xml: version other than 1.0"`,
///   `"xml: DOCTYPE"`;
/// - `Corrupt("xml: ...")` for anything not well-formed.
#[derive(Debug, Default, Clone, Copy)]
pub struct XmlDecoder;

impl Decoder for XmlDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let utf16 = input.starts_with(&[0xFF, 0xFE]) || input.starts_with(&[0xFE, 0xFF]);
        if utf16 {
            let converted =
                decode_text(input).map_err(|_| Error::Corrupt("xml: invalid UTF-16"))?;
            let value = parse(converted.as_bytes(), limits, true)?;
            return Ok(Object::Data(value.into_owned()));
        }
        let input = input.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(input);
        parse(input, limits, false).map(Object::Data)
    }
}

/// The document's value; text and names borrow from `input` unless newlines
/// had to be normalized.
fn parse<'a>(input: &'a [u8], limits: &Limits, utf16: bool) -> Result<Value<'a>> {
    match normalize_newlines(input) {
        Cow::Borrowed(input) => parse_normalized(input, limits, utf16),
        Cow::Owned(input) => parse_normalized(&input, limits, utf16).map(Value::into_owned),
    }
}

fn parse_normalized<'a>(input: &'a [u8], limits: &Limits, utf16: bool) -> Result<Value<'a>> {
    match std::str::from_utf8(input) {
        Ok(text) => Parser::new(text, *limits, utf16).document(),
        Err(err) => {
            // A declared non-UTF-8 encoding explains the bad bytes better.
            let valid = std::str::from_utf8(&input[..err.valid_up_to()]).unwrap_or_default();
            Parser::new(valid, *limits, utf16).xml_decl()?;
            Err(Error::Corrupt("xml: invalid UTF-8"))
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
    /// The element's map so far: `("@name", String)` per attribute in
    /// document order, then one entry per child name in order of first
    /// appearance.
    map: Map<'a>,
    /// How many of `map`'s entries are attributes.
    attrs: usize,
    /// Child entries that became arrays: nodes, counted when the element
    /// closes.
    arrays: usize,
    /// Child name → position among the child entries, for those past the
    /// first `LINEAR`.
    index: Option<HashMap<&'a str, usize>>,
    /// Borrowed from the input while it is one slice of it.
    text: Cow<'a, str>,
    /// Where the text since the last child element's start tag begins.
    segment: usize,
}

impl<'a> Frame<'a> {
    /// Adds a closed child's content: a new entry for a new name, else into
    /// that name's array.
    fn push_child(&mut self, name: &'a str, value: Value<'a>) {
        let children = &mut self.map[self.attrs..];
        let count = children.len();
        let found = children[..count.min(LINEAR)]
            .iter()
            .position(|(key, _)| key == name)
            .or_else(|| self.index.as_ref()?.get(name).copied());
        match found {
            Some(at) => match &mut children[at].1 {
                // Element content is a String or a Map, so an Array here is
                // this name's group.
                Value::Array(values) => values.push(value),
                first => {
                    let mut values = Vec::with_capacity(4);
                    values.push(std::mem::replace(first, Value::Null));
                    values.push(value);
                    *first = Value::Array(values);
                    self.arrays += 1;
                }
            },
            None => {
                if count >= LINEAR {
                    self.index
                        .get_or_insert_with(HashMap::new)
                        .insert(name, count);
                }
                self.map.push((Cow::Borrowed(name), value));
            }
        }
    }

    /// Drops the current text segment when it is whitespace only, and starts
    /// a new one.
    fn end_segment(&mut self) {
        if self.text[self.segment..].chars().all(is_space) {
            match &mut self.text {
                Cow::Borrowed(text) => *text = &text[..self.segment],
                Cow::Owned(text) => text.truncate(self.segment),
            }
        }
        self.segment = self.text.len();
    }
}

/// `text.chars().all(is_xml_char)`, faster: in UTF-8 the only non-`Char`s
/// are the control bytes but tab, LF and CR, and U+FFFE and U+FFFF
/// (`EF BF BE`, `EF BF BF`).
fn all_xml_chars(text: &str) -> bool {
    let bytes = text.as_bytes();
    if !bytes
        .iter()
        .all(|&b| b >= 0x20 || matches!(b, b'\t' | b'\n' | b'\r'))
    {
        return false;
    }
    let mut rest = bytes;
    while let Some(at) = rest.iter().position(|&b| b == 0xEF) {
        if rest[at + 1] == 0xBF && rest[at + 2] >= 0xBE {
            return false;
        }
        rest = &rest[at + 3..];
    }
    true
}

/// Appends `chunk` of the input to `text`, which stays a borrow of the input
/// while it is empty or a single chunk.
fn append<'a>(text: &mut Cow<'a, str>, chunk: &'a str) {
    if text.is_empty() {
        *text = Cow::Borrowed(chunk);
    } else {
        text.to_mut().push_str(chunk);
    }
}

struct Parser<'a> {
    text: &'a str,
    pos: usize,
    limits: Limits,
    nodes: u64,
    /// The input had a UTF-16 BOM, so the declaration may say UTF-16.
    utf16: bool,
    /// Emptied element maps, reused while building the next ones.
    spare: Vec<Map<'a>>,
}

type Map<'a> = Vec<(Cow<'a, str>, Value<'a>)>;

impl<'a> Parser<'a> {
    fn new(text: &'a str, limits: Limits, utf16: bool) -> Self {
        Parser {
            text,
            pos: 0,
            limits,
            nodes: 0,
            utf16,
            spare: Vec::new(),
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
        let bytes = rest.as_bytes();
        // ASCII `NameChar`s, a byte at a time; a non-ASCII byte after them
        // sends the name through the full productions.
        let ascii = bytes
            .iter()
            .position(|&b| !(b.is_ascii_alphanumeric() || matches!(b, b':' | b'_' | b'-' | b'.')))
            .unwrap_or(bytes.len());
        let mut end = 0;
        if bytes.get(ascii).is_some_and(|b| !b.is_ascii()) {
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
        } else if bytes.first().is_some_and(|&b| is_name_start(char::from(b))) {
            end = ascii;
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

    fn document(&mut self) -> Result<Value<'a>> {
        if !all_xml_chars(self.text) {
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
    /// an encoding, if any, of UTF-8, or UTF-16 for input with a UTF-16 BOM.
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
            let declared = if self.utf16 { "UTF-16" } else { "UTF-8" };
            if !encoding.eq_ignore_ascii_case(declared) {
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
    fn element(&mut self) -> Result<(Cow<'a, str>, Value<'a>)> {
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
                        Some(parent) => parent.push_child(name, value),
                        None => return Ok((Cow::Borrowed(name), value)),
                    }
                }
                let Some(top) = stack.last_mut() else {
                    return Err(Error::Corrupt("xml: unclosed element"));
                };
                // Dispatch on the next byte or two: the same checks, in the
                // same order, as trying each token in turn.
                let bytes = self.text.as_bytes();
                match bytes.get(self.pos) {
                    None => return Err(Error::Corrupt("xml: unclosed element")),
                    Some(b'<') => match bytes.get(self.pos + 1) {
                        Some(b'/') => {
                            self.pos += 2;
                            let name = self.name()?;
                            self.skip_space();
                            self.expect(">", "xml: malformed end tag")?;
                            if name != top.name {
                                return Err(Error::Corrupt("xml: mismatched end tag"));
                            }
                            closed = stack.pop();
                        }
                        Some(b'!') => {
                            if self.eat("<!--") {
                                self.comment()?;
                            } else if self.eat("<![CDATA[") {
                                let rest = self.rest();
                                let end = rest
                                    .find("]]>")
                                    .ok_or(Error::Corrupt("xml: unterminated CDATA section"))?;
                                append(&mut top.text, &rest[..end]);
                                self.pos += end + 3;
                            } else if self.rest().starts_with("<!DOCTYPE") {
                                return Err(Error::UnsupportedFeature("xml: DOCTYPE"));
                            } else {
                                return Err(Error::Corrupt("xml: invalid markup"));
                            }
                        }
                        Some(b'?') => {
                            self.pos += 2;
                            self.pi()?;
                        }
                        _ => {
                            top.end_segment();
                            break;
                        }
                    },
                    Some(b'&') => {
                        self.pos += 1;
                        self.reference(top.text.to_mut())?;
                    }
                    Some(_) => {
                        let rest = self.rest();
                        let len = rest
                            .bytes()
                            .position(|b| b == b'<' || b == b'&')
                            .unwrap_or(rest.len());
                        let chunk = &rest[..len];
                        if chunk.as_bytes().contains(&b']') && chunk.contains("]]>") {
                            return Err(Error::Corrupt("xml: ']]>' in text"));
                        }
                        append(&mut top.text, chunk);
                        self.pos += len;
                    }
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
            map: self.spare.pop().unwrap_or_default(),
            attrs: 0,
            arrays: 0,
            index: None,
            text: Cow::Borrowed(""),
            segment: 0,
        };
        // Attribute names past the first `LINEAR`.
        let mut seen = None;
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
            let count = frame.map.len();
            if frame.map[..count.min(LINEAR)]
                .iter()
                .any(|(key, _)| key[1..] == *attr)
                || (count >= LINEAR && !seen.get_or_insert_with(HashSet::new).insert(attr))
            {
                return Err(Error::Corrupt("xml: duplicate attribute"));
            }
            self.count_node()?;
            let mut key = String::with_capacity(1 + attr.len());
            key.push('@');
            key.push_str(attr);
            frame.map.push((Cow::Owned(key), Value::String(value)));
            frame.attrs += 1;
        }
    }

    /// A quoted attribute value, normalized per XML 1.0 §3.3.3 for CDATA
    /// attributes: references are replaced, and literal whitespace becomes a
    /// space.
    fn attr_value(&mut self) -> Result<Cow<'a, str>> {
        let quote = match self.peek() {
            Some(quote @ (b'"' | b'\'')) => quote,
            _ => return Err(Error::Corrupt("xml: unquoted attribute value")),
        };
        self.pos += 1;
        let mut value = Cow::Borrowed("");
        loop {
            let rest = self.rest();
            let len = rest
                .bytes()
                .position(|b| b == quote || matches!(b, b'<' | b'&' | b'\t' | b'\n' | b'\r'))
                .ok_or(Error::Corrupt("xml: unterminated attribute value"))?;
            append(&mut value, &rest[..len]);
            self.pos += len + 1;
            match rest.as_bytes()[len] {
                b'<' => return Err(Error::Corrupt("xml: '<' in attribute value")),
                b'&' => self.reference(value.to_mut())?,
                b if b == quote => return Ok(value),
                _ => value.to_mut().push(' '),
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

    /// A closed element's content, by the Primateria XML convention.
    fn finish(&mut self, mut frame: Frame<'a>) -> Result<Value<'a>> {
        if frame.map.is_empty() {
            self.spare.push(frame.map);
            return Ok(Value::String(frame.text));
        }
        let text = if frame.map.len() == frame.attrs {
            std::mem::take(&mut frame.text)
        } else {
            frame.end_segment();
            match frame.text {
                Cow::Borrowed(text) => Cow::Borrowed(text.trim_matches(is_space)),
                Cow::Owned(text) => Cow::Owned(text.trim_matches(is_space).to_owned()),
            }
        };
        for _ in 0..frame.arrays {
            self.count_node()?;
        }
        let mut map = if frame.map.len() < LINEAR {
            // Built in a reused buffer: move it into one of the exact size.
            let mut map = Vec::with_capacity(frame.map.len() + usize::from(!text.is_empty()));
            map.append(&mut frame.map);
            self.spare.push(frame.map);
            map
        } else {
            frame.map
        };
        if !text.is_empty() {
            self.count_node()?;
            map.push((Cow::Borrowed("#text"), Value::String(text)));
        }
        Ok(Value::Map(map))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(input: &[u8]) -> Value<'_> {
        match XmlDecoder.decode(input, &DecodeContext::new(&Limits::default())) {
            Ok(Object::Data(value)) => value,
            other => panic!("{other:?}"),
        }
    }

    /// Every key and string of `value`, with whether it borrows the input.
    fn strings<'v>(value: &'v Value<'_>, out: &mut Vec<(&'v str, bool)>) {
        let borrowed = |text: &Cow<'_, str>| matches!(text, Cow::Borrowed(_));
        match value {
            Value::String(text) => out.push((text, borrowed(text))),
            Value::Array(items) => items.iter().for_each(|item| strings(item, out)),
            Value::Map(entries) => {
                for (key, item) in entries {
                    out.push((key, borrowed(key)));
                    strings(item, out);
                }
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn names_and_text_borrow_from_the_input_unless_rewritten() {
        let input = b"<r a=\"1\" b=\"x&amp;y\"><n>text</n><n><![CDATA[cd]]></n>\
            <m>a&lt;b</m> tail </r>";
        let value = decode(input);
        let mut found = Vec::new();
        strings(&value, &mut found);
        assert_eq!(
            found,
            [
                ("r", true),
                ("@a", false),
                ("1", true),
                ("@b", false),
                ("x&y", false),
                ("n", true),
                ("text", true),
                ("cd", true),
                ("m", true),
                ("a<b", false),
                ("#text", true),
                ("tail", true),
            ]
        );
    }

    #[test]
    fn all_xml_chars_matches_the_char_production() {
        for c in [
            '\0',
            '\u{8}',
            '\t',
            '\n',
            '\r',
            ' ',
            '\u{7F}',
            '\u{85}',
            'é',
            '\u{D7FF}',
            '\u{E000}',
            '\u{EFBF}',
            '\u{FFFD}',
            '\u{FFFE}',
            '\u{FFFF}',
            '\u{10000}',
            '\u{10FFFF}',
        ] {
            let text = format!("a{c}b");
            let expected = text.chars().all(is_xml_char);
            assert_eq!(all_xml_chars(&text), expected, "{c:?}");
        }
    }

    #[test]
    fn names_take_ascii_and_other_name_chars() {
        let value = decode("<r><a·b/><é1/><c.d-e:f_0/></r>".as_bytes());
        let mut found = Vec::new();
        strings(&value, &mut found);
        let names: Vec<&str> = found.iter().map(|&(text, _)| text).collect();
        assert_eq!(names, ["r", "a·b", "", "é1", "", "c.d-e:f_0", ""]);
        for input in ["<-r/>", "<1r/>", "<r><·b/></r>"] {
            let result =
                XmlDecoder.decode(input.as_bytes(), &DecodeContext::new(&Limits::default()));
            assert!(
                matches!(result, Err(Error::Corrupt("xml: invalid name"))),
                "{input}: {result:?}"
            );
        }
    }

    #[test]
    fn crlf_input_gives_the_same_values_owned() {
        let value = decode(b"<r>\r\n<n>a\r\nb</n>\r\n</r>");
        let mut found = Vec::new();
        strings(&value, &mut found);
        assert_eq!(found, [("r", false), ("n", false), ("a\nb", false)]);
    }
}
