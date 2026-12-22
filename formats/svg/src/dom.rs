//! The XML of an SVG file as a tree.

use std::borrow::Cow;
use std::collections::HashMap;

use primateria_core::{entities, Error, Limits, Result};

pub(crate) const SVG_NS: &str = "http://www.w3.org/2000/svg";

const BAD: Error = Error::Corrupt("svg: malformed XML");

#[derive(Debug, Default)]
pub(crate) struct Node {
    /// Without its prefix when that is SVG's; other elements keep theirs, so
    /// that `x:path` is not taken for a path.
    pub(crate) name: String,
    /// `xlink:href` is `href`; other names are as written.
    pub(crate) attrs: Vec<(String, String)>,
    pub(crate) children: Vec<usize>,
    pub(crate) parent: Option<usize>,
    /// The text directly inside.
    pub(crate) text: String,
}

impl Node {
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        let found = self.attrs.iter().find(|(key, _)| key == name);
        found.map(|(_, value)| value.as_str())
    }

    /// The value of a property that is also an attribute, such as `width`:
    /// `cascade` puts the strongest last.
    pub(crate) fn value(&self, name: &str) -> Option<&str> {
        let found = self.attrs.iter().rfind(|(key, _)| key == name);
        found.map(|(_, value)| value.trim())
    }
}

/// The elements in document order; the first is the root.
pub(crate) fn parse(text: &str, limits: &Limits) -> Result<Vec<Node>> {
    let mut parser = Parser {
        rest: text,
        entities: HashMap::new(),
        expanded: 0,
    };
    let mut nodes: Vec<Node> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    // The prefix that means SVG, if the root has one.
    let mut prefix = String::new();
    loop {
        let rest = parser.rest;
        let Some(tag) = rest.find('<') else {
            return if open.is_empty() && !nodes.is_empty() {
                Ok(nodes)
            } else {
                Err(BAD)
            };
        };
        if let Some(&at) = open.last() {
            let text = parser.unescape(&rest[..tag])?;
            nodes[at].text.push_str(&text);
        }
        let rest = &rest[tag..];
        if rest.starts_with("<?") {
            parser.skip_past(rest, "?>")?;
        } else if let Some(comment) = rest.strip_prefix("<!--") {
            parser.skip_past(comment, "-->")?;
        } else if let Some(inside) = rest.strip_prefix("<![CDATA[") {
            let end = inside.find("]]>").ok_or(BAD)?;
            if let Some(&at) = open.last() {
                nodes[at].text.push_str(&inside[..end]);
            }
            parser.rest = &inside[end + 3..];
        } else if rest.starts_with("<!") {
            parser.doctype(rest)?;
        } else if let Some(end) = rest.strip_prefix("</") {
            parser.skip_past(end, ">")?;
            let name = end.split('>').next().unwrap_or("").trim_end();
            let at = open.pop().ok_or(BAD)?;
            if name.strip_prefix(&prefix).unwrap_or(name) != nodes[at].name {
                return Err(BAD);
            }
        } else {
            let end = tag_end(rest).ok_or(BAD)?;
            parser.rest = &rest[end + 1..];
            let inner = &rest[1..end];
            let closed = inner.ends_with('/');
            let inner = inner.strip_suffix('/').unwrap_or(inner);
            let split = inner.find(is_space).unwrap_or(inner.len());
            let attrs = parser.attrs(&inner[split..])?;
            if nodes.is_empty() {
                let ours = attrs.iter().find(|(_, value)| value == SVG_NS);
                if let Some(name) = ours.and_then(|(key, _)| key.strip_prefix("xmlns:")) {
                    prefix = format!("{name}:");
                }
            } else if open.is_empty() {
                return Err(BAD);
            }
            let name = &inner[..split];
            let at = nodes.len();
            limits.check_data_nodes(at as u64 + 1)?;
            nodes.push(Node {
                name: name.strip_prefix(&prefix).unwrap_or(name).to_owned(),
                attrs,
                parent: open.last().copied(),
                ..Node::default()
            });
            if let Some(&parent) = open.last() {
                nodes[parent].children.push(at);
            }
            if !closed {
                open.push(at);
                limits.check_data_depth(open.len() as u32)?;
            }
        }
    }
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// The `>` closing the tag that starts `rest`, skipping quoted values.
fn tag_end(rest: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in rest.bytes().enumerate() {
        match (quote, c) {
            (None, b'"' | b'\'') => quote = Some(c),
            (Some(q), _) if c == q => quote = None,
            (None, b'>') => return Some(i),
            _ => {}
        }
    }
    None
}

struct Parser<'s> {
    rest: &'s str,
    /// The entities the DOCTYPE declares, which Illustrator uses for namespaces.
    entities: HashMap<&'s str, &'s str>,
    /// Bytes that those entities have put in.
    expanded: usize,
}

impl<'s> Parser<'s> {
    fn skip_past(&mut self, rest: &'s str, close: &str) -> Result<()> {
        self.rest = &rest[rest.find(close).ok_or(BAD)? + close.len()..];
        Ok(())
    }

    fn doctype(&mut self, rest: &'s str) -> Result<()> {
        let end = rest.find(['[', '>']).ok_or(BAD)?;
        if rest.as_bytes()[end] == b'>' {
            self.rest = &rest[end + 1..];
            return Ok(());
        }
        let mut rest = &rest[end + 1..];
        loop {
            rest = rest.trim_start_matches(is_space);
            if let Some(after) = rest.strip_prefix(']') {
                return self.skip_past(after, ">");
            }
            let end = if rest.starts_with("<!--") {
                rest.find("-->").ok_or(BAD)? + 2
            } else {
                tag_end(rest).ok_or(BAD)?
            };
            if let Some(entity) = rest[..end].strip_prefix("<!ENTITY") {
                let entity = entity.trim_matches(is_space);
                if let Some((name, value)) = entity.split_once(is_space) {
                    let value = value.trim_matches(is_space);
                    let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''));
                    let inside = quote.and_then(|q| value[1..].strip_suffix(q));
                    if let Some(inside) = inside {
                        self.entities.entry(name).or_insert(inside);
                    }
                }
            }
            rest = &rest[end + 1..];
        }
    }

    fn attrs(&mut self, text: &str) -> Result<Vec<(String, String)>> {
        let mut out = Vec::new();
        let mut rest = text.trim_matches(is_space);
        while !rest.is_empty() {
            let (name, after) = rest.split_once('=').ok_or(BAD)?;
            let name = name.trim_end_matches(is_space);
            let after = after.trim_start_matches(is_space);
            let quote = after.chars().next().ok_or(BAD)?;
            if !matches!(quote, '"' | '\'') {
                return Err(BAD);
            }
            let (value, after) = after[1..].split_once(quote).ok_or(BAD)?;
            let name = if name.ends_with(":href") {
                "href"
            } else {
                name
            };
            out.push((name.to_owned(), self.unescape(value)?.into_owned()));
            rest = after.trim_start_matches(is_space);
        }
        Ok(out)
    }

    fn unescape<'t>(&mut self, text: &'t str) -> Result<Cow<'t, str>> {
        if !text.contains('&') {
            return Ok(Cow::Borrowed(text));
        }
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find('&') {
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            let end = rest.find(';').ok_or(BAD)?;
            if let Some(value) = self.entities.get(&rest[1..end]) {
                // Its own references stay as they are: nothing SVG needs has any.
                self.expanded += value.len();
                if self.expanded > 1 << 24 {
                    return Err(Error::LimitExceeded("svg: entities"));
                }
                out.push_str(value);
                rest = &rest[end + 1..];
            } else if let Some(after) = rest.strip_prefix("&apos;") {
                out.push('\'');
                rest = after;
            } else {
                let (decoded, used) = entities::decode(rest).ok_or(BAD)?;
                out.push_str(&decoded);
                rest = &rest[used..];
            }
        }
        out.push_str(rest);
        Ok(Cow::Owned(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(text: &str) -> Vec<Node> {
        parse(text, &Limits::default()).unwrap()
    }

    #[test]
    fn prefixes_entities_and_text() {
        let nodes = tree(
            r##"<?xml version="1.0"?><!-- a > b -->
            <!DOCTYPE svg PUBLIC "x" "y" [ <!ENTITY ns "http://www.w3.org/2000/svg"> <!-- ]> --> ]>
            <s:svg xmlns:s="&ns;" xmlns:x="other"><s:style>a<![CDATA[<b]]>&lt;</s:style>
            <x:path d='1 > 0'/><s:use xlink:href = "#a"/></s:svg>"##,
        );
        let names: Vec<&str> = nodes.iter().map(|node| node.name.as_str()).collect();
        assert_eq!(names, ["svg", "style", "x:path", "use"]);
        assert_eq!(nodes[1].text, "a<b<");
        assert_eq!(nodes[2].attr("d"), Some("1 > 0"));
        assert_eq!(nodes[3].attr("href"), Some("#a"));
        assert_eq!(nodes[0].children, [1, 2, 3]);
        assert_eq!(nodes[3].parent, Some(0));
    }

    #[test]
    fn malformed() {
        for text in [
            "",
            "<svg><g></svg></g>",
            "<svg>",
            "<svg/><svg/>",
            "<svg a=b/>",
            "</svg>",
            "<svg a='&no;'/>",
        ] {
            let result = parse(text, &Limits::default());
            assert!(matches!(result, Err(Error::Corrupt(_))), "{text}");
        }
    }
}
