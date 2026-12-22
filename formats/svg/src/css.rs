//! Style sheets: which declarations apply to each element.
//!
//! Selectors are made of element names, `.class`, `#id` and `[name=value]`,
//! with the descendant and `>` combinators. A rule with anything else, such as
//! `:hover`, applies to nothing; so do the rules inside `@media` and other
//! blocks.

use std::collections::HashMap;

use primateria_core::{Error, Result};

use crate::dom::Node;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Test {
    Tag(String),
    Class(String),
    Id(String),
    Attr(String, Option<String>),
}

/// The tests on one element, and whether the next to the left is its parent.
#[derive(Debug, Default)]
struct Compound {
    tests: Vec<Test>,
    child: bool,
}

struct Rule {
    /// From right to left.
    selector: Vec<Compound>,
    /// Ids, then classes and attributes, then element names.
    specificity: [usize; 3],
    declarations: usize,
}

#[derive(Debug, Clone, PartialEq)]
struct Declaration {
    name: String,
    value: String,
    important: bool,
}

/// Adds what the style sheets and `style` attributes say to the attributes of
/// each element, the strongest last. `work` counts what it takes.
pub(crate) fn cascade(nodes: &mut [Node], work: &mut u64, most: u64) -> Result<()> {
    let mut rules: Vec<Rule> = Vec::new();
    let mut blocks: Vec<Vec<Declaration>> = Vec::new();
    for node in nodes.iter().filter(|node| node.name == "style") {
        if matches!(node.attr("type"), None | Some("" | "text/css")) {
            sheet(&without_comments(&node.text), &mut rules, &mut blocks);
        }
    }
    // The rules by a test their element must pass, so that few are tried.
    let mut by_test: HashMap<Option<&Test>, Vec<usize>> = HashMap::new();
    for (i, rule) in rules.iter().enumerate() {
        let tests = &rule.selector[0].tests;
        let narrow = |test: &&Test| matches!(test, Test::Class(_) | Test::Id(_));
        let key = tests.iter().find(narrow);
        let key = key.or_else(|| tests.iter().find(|test| matches!(test, Test::Tag(_))));
        by_test.entry(key).or_default().push(i);
    }
    let mut added: Vec<Vec<(String, String)>> = Vec::with_capacity(nodes.len());
    for at in 0..nodes.len() {
        let node = &nodes[at];
        let mut keys = vec![None, Some(Test::Tag(node.name.clone()))];
        keys.extend(node.attr("id").map(|id| Some(Test::Id(id.to_owned()))));
        let classes = node.attr("class").unwrap_or("").split_ascii_whitespace();
        keys.extend(classes.map(|class| Some(Test::Class(class.to_owned()))));
        let mut found: Vec<usize> = Vec::new();
        for key in &keys {
            for &rule in by_test.get(&key.as_ref()).into_iter().flatten() {
                if matches(nodes, at, &rules[rule].selector, work, most) {
                    found.push(rule);
                }
            }
        }
        if *work > most {
            return Err(Error::LimitExceeded("svg: work"));
        }
        found.sort_by_key(|&rule| (rules[rule].specificity, rule));
        found.dedup();
        let own = declarations(&without_comments(node.attr("style").unwrap_or("")));
        let sheets = found
            .iter()
            .flat_map(|&rule| &blocks[rules[rule].declarations]);
        let (strong, weak): (Vec<_>, Vec<_>) = sheets
            .chain(&own)
            .partition(|declaration| declaration.important);
        *work += (strong.len() + weak.len()) as u64 * 8;
        // Only the last of each name: the others would never be seen.
        let mut last: HashMap<&str, &str> = HashMap::new();
        for declaration in weak.into_iter().chain(strong) {
            last.insert(&declaration.name, &declaration.value);
        }
        let owned = |(name, value): (&str, &str)| (name.to_owned(), value.to_owned());
        added.push(last.into_iter().map(owned).collect());
    }
    for (at, added) in added.into_iter().enumerate() {
        nodes[at].attrs.extend(added);
        // Variables first: the other values may name one that comes later.
        for variables in [true, false] {
            for i in 0..nodes[at].attrs.len() {
                let (name, value) = &nodes[at].attrs[i];
                if name.starts_with("--") == variables && value.contains("var(") {
                    *work += value.len() as u64;
                    let new = substitute(nodes, at, value);
                    let (name, value) = &mut nodes[at].attrs[i];
                    match new {
                        Some(new) => *value = new,
                        // As if it were not there.
                        None => name.clear(),
                    }
                }
            }
        }
    }
    Ok(())
}

/// The most text that variables make of one value.
const MAX_VALUE: usize = 1 << 12;

/// `value` with each `var(--name, instead)` replaced by the variable's value in
/// the nearest element that sets it; `None` when one has neither.
fn substitute(nodes: &[Node], at: usize, value: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = value;
    while let Some((before, after)) = rest.split_once("var(") {
        let mut depth = 1;
        let end = after.bytes().position(|b| {
            depth += i32::from(b == b'(') - i32::from(b == b')');
            depth == 0
        })?;
        let (name, instead) = match after[..end].split_once(',') {
            Some((name, instead)) => (name.trim(), Some(instead.trim())),
            None => (after[..end].trim(), None),
        };
        let mut up = Some(at);
        let mut found = None;
        while let (Some(at), None) = (up, found) {
            // One that itself names a variable not known yet is left out.
            found = nodes[at]
                .value(name)
                .filter(|value| !value.contains("var("));
            up = nodes[at].parent;
        }
        out.push_str(before);
        match (found, instead) {
            (Some(found), _) => out.push_str(found),
            (None, Some(instead)) if instead.contains("var(") => {
                out.push_str(&substitute(nodes, at, instead)?);
            }
            (None, instead) => out.push_str(instead?),
        }
        if out.len() > MAX_VALUE {
            return None;
        }
        rest = &after[end + 1..];
    }
    Some(out + rest)
}

impl Compound {
    fn passes(&self, node: &Node) -> bool {
        self.tests.iter().all(|test| match test {
            Test::Tag(name) => node.name == *name,
            Test::Id(id) => node.attr("id") == Some(id),
            Test::Class(class) => node
                .attr("class")
                .is_some_and(|all| all.split_ascii_whitespace().any(|one| one == class)),
            Test::Attr(name, None) => node.attr(name).is_some(),
            Test::Attr(name, value) => node.attr(name) == value.as_deref(),
        })
    }
}

/// Whether element `at` passes `selector`. Gives up, with `work` past `most`,
/// when trying every ancestor for every part takes too long.
fn matches(nodes: &[Node], at: usize, selector: &[Compound], work: &mut u64, most: u64) -> bool {
    *work += 1;
    if *work > most || !selector[0].passes(&nodes[at]) {
        return false;
    }
    if selector.len() == 1 {
        return true;
    }
    let mut up = nodes[at].parent;
    while let Some(parent) = up {
        if matches(nodes, parent, &selector[1..], work, most) {
            return true;
        }
        up = nodes[parent].parent.filter(|_| !selector[0].child);
    }
    false
}

fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("/*") {
        out.push_str(before);
        rest = after.split_once("*/").map_or("", |(_, after)| after);
    }
    out + rest
}

fn sheet(text: &str, rules: &mut Vec<Rule>, blocks: &mut Vec<Vec<Declaration>>) {
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let Some(at) = rest.find(['{', ';']) else {
            return;
        };
        let head = rest[..at].trim();
        if rest.as_bytes()[at] == b';' {
            // `@import url(x);`
            rest = rest[at + 1..].trim_start();
            continue;
        }
        let body = &rest[at + 1..];
        let mut depth = 1;
        let end = body.bytes().position(|b| {
            depth += i32::from(b == b'{') - i32::from(b == b'}');
            depth == 0
        });
        let end = end.unwrap_or(body.len());
        if !head.starts_with('@') {
            for one in head.split(',') {
                if let Some(selector) = selector(one.trim()) {
                    let tests = || selector.iter().flat_map(|compound| &compound.tests);
                    let count = |of: fn(&&Test) -> bool| tests().filter(of).count();
                    rules.push(Rule {
                        specificity: [
                            count(|test| matches!(test, Test::Id(_))),
                            count(|test| matches!(test, Test::Class(_) | Test::Attr(..))),
                            count(|test| matches!(test, Test::Tag(_))),
                        ],
                        selector,
                        declarations: blocks.len(),
                    });
                }
            }
            blocks.push(declarations(&body[..end]));
        }
        rest = body.get(end + 1..).unwrap_or("").trim_start();
    }
}

fn selector(text: &str) -> Option<Vec<Compound>> {
    let mut out: Vec<Compound> = Vec::new();
    let mut child = false;
    for word in text.replace('>', " > ").split_ascii_whitespace() {
        if word == ">" {
            child = true;
            continue;
        }
        let mut compound = Compound {
            tests: Vec::new(),
            child: std::mem::take(&mut child),
        };
        let mut rest = word;
        while !rest.is_empty() {
            let kind = rest.as_bytes()[0];
            if kind == b'[' {
                let (inside, after) = rest[1..].split_once(']')?;
                let (name, value) = match inside.split_once('=') {
                    Some((name, value)) => (name, Some(value.trim_matches(['"', '\'']).to_owned())),
                    None => (inside, None),
                };
                if name.ends_with(['~', '|', '^', '$', '*']) {
                    return None;
                }
                compound.tests.push(Test::Attr(name.to_owned(), value));
                rest = after;
                continue;
            }
            let start = usize::from(matches!(kind, b'.' | b'#' | b'*'));
            let end = rest[start..].find(['.', '#', '[', ':', '*', '+', '~', '\\']);
            let end = end.map_or(rest.len(), |end| end + start);
            let name = rest[start..end].to_owned();
            match kind {
                b'*' if name.is_empty() => {}
                _ if name.is_empty() => return None,
                b'.' => compound.tests.push(Test::Class(name)),
                b'#' => compound.tests.push(Test::Id(name)),
                _ => compound.tests.push(Test::Tag(name)),
            }
            rest = &rest[end..];
        }
        out.push(compound);
    }
    out.reverse();
    (!out.is_empty()).then_some(out)
}

fn declarations(text: &str) -> Vec<Declaration> {
    let mut out = Vec::new();
    for one in split_outside(text, b';') {
        let Some((name, value)) = one.split_once(':') else {
            continue;
        };
        let value = value.trim();
        let plain = value.strip_suffix("important").map(str::trim_end);
        let plain = plain.and_then(|value| value.strip_suffix('!'));
        out.push(Declaration {
            name: name.trim().to_ascii_lowercase(),
            value: plain.unwrap_or(value).trim_end().to_owned(),
            important: plain.is_some(),
        });
    }
    out
}

/// `text` split at each `at` that is outside quotes and parentheses.
fn split_outside(text: &str, at: u8) -> Vec<&str> {
    let (mut quote, mut depth, mut start) = (None, 0, 0);
    let mut out = Vec::new();
    for (i, b) in text.bytes().enumerate() {
        match (quote, b) {
            (Some(q), _) if q == b => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'(') => depth += 1,
            (None, b')') => depth -= 1,
            _ if b == at && depth <= 0 => {
                out.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&text[start..]);
    out
}

#[cfg(test)]
mod tests {
    use primateria_core::Limits;

    use super::*;

    /// The `fill` of each element that has one.
    fn fills(text: &str) -> Vec<String> {
        let mut nodes = crate::dom::parse(text, &Limits::default()).unwrap();
        cascade(&mut nodes, &mut 0, 1 << 20).unwrap();
        let last = |node: &Node| node.attrs.iter().rfind(|(name, _)| name == "fill").cloned();
        nodes
            .iter()
            .filter_map(last)
            .map(|(_, value)| value)
            .collect()
    }

    #[test]
    fn the_strongest_declaration_is_last() {
        let sheet = "/* {} */ @import url(x;y); @media print { .a { fill: no } }
            .a, #none { fill: class; stroke: url('a;b') } path { fill: tag } .b:hover { fill: no }
            #i { fill: id } g > .c { fill: child } svg .d.e { fill: both }
            [k=v] { fill: attribute } .f { fill: strong ! important }";
        let body = "<path class='x a'/><path/><path id='i' class='a'/><g><path class='c'/>
            <a><path class='c'/></a></g><path class='d'/><path class='e d'/><path k='v'/>
            <path class='f' style='fill:own'/><path style='FILL : own;' fill='attr'/>
            <circle fill='attr'/><path class='b'/>";
        assert_eq!(
            fills(&format!("<svg><style>{sheet}</style>{body}</svg>")),
            [
                "class",
                "tag",
                "id",
                "child",
                "tag",
                "tag",
                "both",
                "attribute",
                "strong",
                "own",
                "attr",
                "tag"
            ]
        );
    }

    #[test]
    fn variables() {
        let text = "<svg style='--a: red; --b: var(--a); --c: var(--no)'><g style='--a: tan'>
            <path fill='var(--a)'/><path fill='var( --b )'/><path fill='var(--c, var(--no, rgb(1,2,3)))'/>
            <path fill='var(--no)'/></g></svg>";
        assert_eq!(fills(text), ["tan", "red", "rgb(1,2,3)"]);
    }

    #[test]
    fn a_costly_selector_is_an_error() {
        let sheet = "g ".repeat(60) + "{ fill: red }";
        let body = "<g>".repeat(100) + &"</g>".repeat(100);
        let text = format!("<svg><style>x {sheet}</style>{body}</svg>");
        let mut nodes = crate::dom::parse(&text, &Limits::default()).unwrap();
        let result = cascade(&mut nodes, &mut 0, 1 << 20);
        assert!(matches!(result, Err(Error::LimitExceeded(_))));
    }
}
