//! Lines into blocks.

use std::collections::{HashMap, HashSet};

use primateria_core::{Align, Block, Error, Inline, Limits, Result, Span, Table};

/// How much text attributes and copied cells may add to a document: a few
/// that repeat each other could fill the memory.
const MAX_EXPANDED: usize = 1 << 24;

pub(crate) const LABELS: [&str; 5] = ["NOTE", "TIP", "IMPORTANT", "WARNING", "CAUTION"];

pub(crate) struct Parser<'l> {
    pub(crate) limits: &'l Limits,
    attributes: HashMap<String, String>,
    expanded: usize,
    nodes: u64,
    /// The markers of the lists being read, outermost first.
    markers: Vec<Marker>,
    /// How many more items to leave before a `+` line attaches its block.
    leave: usize,
    /// Only whether there is a mark is asked: what is inside is not read.
    pub(crate) look: bool,
}

pub(crate) fn document(text: &str, limits: &Limits) -> Result<Vec<Block>> {
    let lines = conditions(text)?;
    let mut parser = Parser {
        limits,
        attributes: HashMap::new(),
        expanded: 0,
        nodes: 0,
        markers: Vec::new(),
        leave: 0,
        look: false,
    };
    let mut blocks = Vec::new();
    let mut at = 0;
    // The header: a title, then lines on the authors and the version.
    loop {
        match lines.get(at) {
            Some(line) if line.is_empty() || is_comment(line) => at += 1,
            Some(_) if parser.attribute_entry(&lines, &mut at)? => {}
            _ => break,
        }
    }
    if let Some(title) = lines.get(at).and_then(|line| line.strip_prefix("= ")) {
        blocks.push(Block::Heading {
            level: 1,
            content: parser.inlines(title.trim(), 1)?,
        });
        at += 1;
        let mut about = Vec::new();
        while let Some(line) = lines.get(at).filter(|line| !line.is_empty()) {
            if parser.attribute_entry(&lines, &mut at)? {
                continue;
            }
            if !is_comment(line) {
                if !about.is_empty() {
                    about.push(Inline::HardBreak);
                }
                about.append(&mut parser.inlines(line, 1)?);
            }
            at += 1;
        }
        if !about.is_empty() {
            blocks.push(Block::Paragraph(about));
        }
    }
    blocks.append(&mut parser.blocks(&lines[at..], 1)?);
    Ok(blocks)
}

/// The lines without trailing white space, and without those that `ifdef` and
/// `ifndef` leave out.
fn conditions(text: &str) -> Result<Vec<&str>> {
    let mut out = Vec::new();
    let mut set: HashSet<String> = HashSet::new();
    // For each open condition, whether its lines are left out.
    let mut open: Vec<bool> = Vec::new();
    let mut hidden = 0;
    for line in text.lines() {
        let line = line.trim_end();
        let skip = hidden > 0;
        if let Some(plain) = line.strip_prefix('\\').filter(|l| directive(l).is_some()) {
            if !skip {
                out.push(plain);
            }
            continue;
        }
        let Some((target, inside)) = directive(line) else {
            if !skip {
                if let Some((name, _, on)) = entry(line) {
                    let name = name.to_ascii_lowercase();
                    if on {
                        set.insert(name);
                    } else {
                        set.remove(&name);
                    }
                }
                out.push(line);
            }
            continue;
        };
        let inside = &inside[..inside.len() - 1];
        match line.split("::").next() {
            Some("endif") => hidden -= usize::from(open.pop() == Some(true)),
            _ if skip => open.push(false),
            Some("include") => return Err(Error::UnsupportedFeature("adoc: include")),
            Some("ifeval") => return Err(Error::UnsupportedFeature("adoc: ifeval")),
            directive => {
                let has = |name: &str| set.contains(&name.trim().to_ascii_lowercase());
                let holds = if target.contains('+') {
                    target.split('+').all(has)
                } else {
                    target.split(',').any(has)
                };
                let holds = holds == (directive == Some("ifdef"));
                if inside.is_empty() {
                    open.push(!holds);
                    hidden += usize::from(!holds);
                } else if holds {
                    out.push(inside);
                }
            }
        }
    }
    Ok(out)
}

/// What is around the `[` of a line for the preprocessor, such as
/// `ifdef::name[]`.
pub(crate) fn directive(line: &str) -> Option<(&str, &str)> {
    let (name, rest) = line.split_once("::")?;
    let known = ["include", "ifdef", "ifndef", "ifeval", "endif"];
    let known = known.contains(&name) && line.ends_with(']');
    known.then(|| rest.split_once('[')).flatten()
}

/// The name in the `{name}` that `rest` starts with.
pub(crate) fn name_reference(rest: &str) -> Option<&str> {
    let rest = rest.strip_prefix('{')?;
    let len = rest.find(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '-'))?;
    (len > 0 && rest[len..].starts_with('}')).then(|| &rest[..len])
}

/// The name, value and whether it sets it, of a line such as `:name: value`,
/// `:name!:` or `:!name:`.
fn entry(line: &str) -> Option<(&str, &str, bool)> {
    let (name, value) = line.strip_prefix(':')?.split_once(':')?;
    let plain = name.trim_matches('!');
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
    let good = !plain.is_empty() && !plain.starts_with('-') && plain.chars().all(word);
    let separate = value.is_empty() || value.starts_with([' ', '\t']);
    (good && separate).then(|| (plain, value.trim(), plain.len() == name.len()))
}

fn is_comment(line: &str) -> bool {
    line.starts_with("//") && !line.starts_with("///")
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fence {
    Comment,
    Listing,
    Literal,
    /// Example, sidebar and open blocks.
    Group,
    Quote,
    Pass,
    Table,
    /// A table whose cells are not separated by `|`.
    Csv,
    Markdown,
}

fn fence(line: &str) -> Option<Fence> {
    if line == "--" {
        return Some(Fence::Group);
    }
    if let Some(language) = line.strip_prefix("```") {
        return (!language.contains('`')).then_some(Fence::Markdown);
    }
    let first = line.chars().next()?;
    if let Some(rest) = line.strip_prefix(['|', '!', ',', ':']) {
        let table = rest.len() >= 3 && rest.bytes().all(|b| b == b'=');
        let kind = if matches!(first, '|' | '!') {
            Fence::Table
        } else {
            Fence::Csv
        };
        return table.then_some(kind);
    }
    if line.len() < 4 || !line.chars().all(|c| c == first) {
        return None;
    }
    Some(match first {
        '/' => Fence::Comment,
        '-' => Fence::Listing,
        '.' => Fence::Literal,
        '=' | '*' => Fence::Group,
        '_' => Fence::Quote,
        '+' => Fence::Pass,
        _ => return None,
    })
}

/// What starts the items of one list and no other around it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Marker {
    Bullet(char, usize),
    Dots(usize),
    Number,
    Letter(bool),
    Roman(bool),
    Callout,
    Term(usize),
}

/// The marker a line starts with, its number, and the text after it. For a
/// term, the text before it is what is left of the line.
fn marker(line: &str) -> Option<(Marker, u64, &str)> {
    let line = line.trim_start();
    let first = line.chars().next()?;
    let (word, rest) = match line.find([' ', '\t']) {
        Some(at) => (&line[..at], line[at..].trim_start()),
        None => (line, ""),
    };
    if !rest.is_empty() {
        let same = word.chars().all(|c| c == first);
        let body = &word[..word.len() - word.chars().last()?.len_utf8()];
        let found = match first {
            '*' if same => Some((Marker::Bullet('*', word.len()), 1)),
            '-' | '\u{2022}' if word.chars().count() == 1 => Some((Marker::Bullet(first, 1), 1)),
            '.' if same => Some((Marker::Dots(word.len()), 1)),
            '<' if word.ends_with('>') => {
                let number = &body[1..];
                let digits = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
                (digits || number == ".").then_some((Marker::Callout, 1))
            }
            '0'..='9' if word.ends_with('.') && body.bytes().all(|b| b.is_ascii_digit()) => {
                body.parse().ok().map(|number| (Marker::Number, number))
            }
            _ if word.ends_with('.') && body.len() == 1 && first.is_ascii_alphabetic() => {
                Some((Marker::Letter(first.is_ascii_uppercase()), 1))
            }
            _ if word.ends_with(')') && !body.is_empty() => {
                let all = |set: &str| body.chars().all(|c| set.contains(c));
                let roman = all("ivxlcdm") || all("IVXLCDM");
                roman.then(|| (Marker::Roman(first.is_ascii_uppercase()), 1))
            }
            _ => None,
        };
        if let Some((marker, number)) = found {
            return Some((marker, number, rest));
        }
    }
    let (at, len) = term(line)?;
    Some((Marker::Term(len), 1, line[at + len..].trim_start()))
}

/// Where the `::` after a term is, and its length: 2 to 4 colons, or 5 to
/// stand for `;;`.
fn term(line: &str) -> Option<(usize, usize)> {
    if line.starts_with("//") {
        return None;
    }
    let mut from = 0;
    while let Some(at) = line[from..].find([':', ';']).map(|at| at + from) {
        let sign = line.as_bytes()[at];
        let len = line[at..].bytes().take_while(|&b| b == sign).count();
        let after = line[at + len..].chars().next();
        let good = if sign == b':' {
            (2..=4).contains(&len)
        } else {
            len == 2
        };
        if at > 0 && good && after.is_none_or(char::is_whitespace) {
            return Some((at, len));
        }
        from = at + len;
    }
    None
}

/// What the lines before a block say about it.
#[derive(Default)]
struct Style<'t> {
    title: Option<&'t str>,
    /// The first value, such as `source`, and the ones after it by position.
    words: Vec<String>,
    /// `name=value`, and `name-option` for `%name`.
    named: Vec<(String, String)>,
}

impl Style<'_> {
    fn is(&self, name: &str) -> bool {
        self.words.first().is_some_and(|word| word == name)
    }

    fn named(&self, name: &str) -> Option<&str> {
        let found = self.named.iter().rev().find(|(n, _)| n == name);
        found.map(|(_, value)| &**value)
    }

    fn option(&self, name: &str) -> bool {
        let listed = |list: &str| list.split(',').any(|option| option.trim() == name);
        self.named(&format!("{name}-option")).is_some()
            || self.named("options").is_some_and(listed)
            || self.named("opts").is_some_and(listed)
    }

    /// A line such as `[source,rust]` or `[#id.role%header,cols=2*]`.
    fn read(&mut self, inside: &str) {
        for (at, (name, value)) in attributes(inside).into_iter().enumerate() {
            match name {
                Some(name) => self.named.push((name, value)),
                None if at == 0 => {
                    let end = value.find(['#', '.', '%']).unwrap_or(value.len());
                    for option in value.split('%').skip(1) {
                        let end = option.find(['#', '.']).unwrap_or(option.len());
                        let name = format!("{}-option", &option[..end]);
                        self.named.push((name, String::new()));
                    }
                    if end > 0 {
                        self.words = vec![value[..end].to_owned()];
                    }
                }
                None => {
                    if self.words.is_empty() {
                        self.words.push(String::new());
                    }
                    self.words.push(value);
                }
            }
        }
    }
}

/// The values in brackets, split at commas outside of quotes, with the names
/// of those that have one.
pub(crate) fn attributes(inside: &str) -> Vec<(Option<String>, String)> {
    let mut quote = None;
    let mut previous = ' ';
    let parts = inside.split(|c: char| {
        match quote {
            Some(q) if c == q && previous != '\\' => quote = None,
            None if matches!(c, '"' | '\'') && matches!(previous, ' ' | ',' | '=') => {
                quote = Some(c);
            }
            _ => {}
        }
        previous = c;
        c == ',' && quote.is_none()
    });
    let plain = |value: &str| {
        let value = value.trim();
        for quote in ['"', '\''] {
            let inside = value
                .strip_prefix(quote)
                .and_then(|v| v.strip_suffix(quote));
            if let Some(inside) = inside {
                return inside.replace(&format!("\\{quote}"), &quote.to_string());
            }
        }
        value.to_owned()
    };
    let named = |part: &str| {
        let (name, value) = part.split_once('=')?;
        let name = name.trim();
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
        let good = !name.is_empty() && name.chars().all(word);
        good.then(|| (Some(name.to_owned()), plain(value)))
    };
    parts
        .map(|part| named(part).unwrap_or_else(|| (None, plain(part))))
        .collect()
}

/// What is between the brackets of a line of attributes, or `None` if it is
/// not one. An anchor, `[[id]]`, gives nothing.
fn style_line(line: &str) -> Option<&str> {
    let inside = line.strip_prefix('[')?.strip_suffix(']')?;
    if inside.starts_with('[') && inside.ends_with(']') {
        return Some("");
    }
    let starts =
        |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '#' | '%' | '"' | ',' | '{');
    (inside.is_empty() || inside.starts_with(starts)).then_some(inside)
}

fn heading(line: &str) -> Option<(u8, &str)> {
    let sign = line.chars().next().filter(|c| matches!(c, '=' | '#'))?;
    let text = line.trim_start_matches(sign);
    let level = line.len() - text.len();
    let good = level <= 6 && text.starts_with([' ', '\t']);
    good.then(|| (level as u8, text.trim()))
}

/// The level of a title from the line under it.
fn underline(title: &str, line: &str) -> Option<u8> {
    let sign = line.chars().next()?;
    let level = "=-~^+".find(sign)? as u8 + 1;
    let len = title.chars().count();
    let good = line.chars().all(|c| c == sign)
        && line.len() >= 2
        && line.len().abs_diff(len) <= 1
        && title.starts_with(char::is_alphanumeric);
    good.then_some(level)
}

fn text(text: &str) -> Inline {
    Inline::Text(text.to_owned())
}

impl Parser<'_> {
    fn blocks(&mut self, lines: &[&str], depth: u32) -> Result<Vec<Block>> {
        self.limits.check_data_depth(depth)?;
        // Lists around this block do not go on inside of it.
        let markers = std::mem::take(&mut self.markers);
        let mut out = Vec::new();
        let mut at = 0;
        while at < lines.len() {
            self.block(lines, &mut at, depth, &mut out)?;
        }
        self.markers = markers;
        Ok(out)
    }

    /// Reads `:name: value`, if the line is one.
    fn attribute_entry(&mut self, lines: &[&str], at: &mut usize) -> Result<bool> {
        let Some((name, value, on)) = lines.get(*at).and_then(|line| entry(line)) else {
            return Ok(false);
        };
        *at += 1;
        let name = name.to_ascii_lowercase();
        if !on {
            self.attributes.remove(&name);
            return Ok(true);
        }
        let mut value = value.to_owned();
        while let Some(start) = value.strip_suffix(" \\") {
            value = format!("{start} {}", lines.get(*at).unwrap_or(&"").trim());
            *at += 1;
        }
        let value = self.expand(&value)?;
        self.attributes.insert(name, value);
        Ok(true)
    }

    /// The value of an attribute, counted against what they may add.
    pub(crate) fn attribute(&mut self, name: &str) -> Result<Option<String>> {
        let value = match self.attributes.get(&name.to_ascii_lowercase()) {
            Some(value) => value.clone(),
            None => match builtin(name) {
                Some(value) => return Ok(Some(value.to_owned())),
                None => return Ok(None),
            },
        };
        self.grow(value.len())?;
        Ok(Some(value))
    }

    /// Counts text that is in the document more often than in the file.
    fn grow(&mut self, len: usize) -> Result<()> {
        self.expanded += len;
        if self.expanded > MAX_EXPANDED {
            return Err(Error::LimitExceeded("adoc: repeated text"));
        }
        Ok(())
    }

    /// `value` with its `{name}`s replaced.
    pub(crate) fn expand(&mut self, value: &str) -> Result<String> {
        let mut out = String::new();
        let mut rest = value;
        while let Some(at) = rest.find('{') {
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            if out.ends_with('\\') {
                out.pop();
            } else if let Some(name) = name_reference(rest) {
                if let Some(value) = self.attribute(name)? {
                    out.push_str(&value);
                    rest = &rest[name.len() + 2..];
                    continue;
                }
            }
            out.push('{');
            rest = &rest[1..];
        }
        out.push_str(rest);
        Ok(out)
    }

    fn count(&mut self) -> Result<()> {
        self.nodes += 1;
        self.limits.check_data_nodes(self.nodes)
    }

    /// Reads the block that starts at or after `at` and what comes with it.
    fn block(
        &mut self,
        lines: &[&str],
        at: &mut usize,
        depth: u32,
        out: &mut Vec<Block>,
    ) -> Result<()> {
        self.count()?;
        let mut style = Style::default();
        let line = loop {
            let Some(&line) = lines.get(*at) else {
                return Ok(());
            };
            if line.is_empty() || is_comment(line) {
                *at += 1;
            } else if self.attribute_entry(lines, at)? {
            } else if let Some(inside) = style_line(line) {
                let inside = self.expand(inside)?;
                style.read(&inside);
                *at += 1;
            } else if line.len() > 1 && line.starts_with('.') && !line[1..].starts_with(['.', ' '])
            {
                style.title = Some(&line[1..]);
                *at += 1;
            } else {
                break line;
            }
        };
        if let Some(title) = style.title {
            let title = self.inlines(title, depth)?;
            out.push(Block::Paragraph(title));
        }
        if let Some(kind) = fence(line) {
            return self.fenced(kind, line, lines, at, &style, depth, out);
        }
        if let Some((level, title)) = heading(line) {
            *at += 1;
            let content = self.inlines(title, depth)?;
            out.push(Block::Heading { level, content });
            return Ok(());
        }
        if let Some(level) = lines.get(*at + 1).and_then(|next| underline(line, next)) {
            *at += 2;
            let content = self.inlines(line, depth)?;
            out.push(Block::Heading { level, content });
            return Ok(());
        }
        let rule = line.len() >= 3 && line.bytes().all(|b| b == b'\'');
        if rule || ["---", "- - -", "***", "* * *"].contains(&line) {
            *at += 1;
            out.push(Block::ThematicBreak);
            return Ok(());
        }
        if line == "<<<" || (line == "+" && self.markers.is_empty()) {
            *at += 1;
            return Ok(());
        }
        if marker(line).is_some() {
            let list = self.list(lines, at, &style, depth + 1)?;
            out.push(list);
            return Ok(());
        }
        if let Some(block) = self.block_macro(line, depth)? {
            *at += 1;
            out.extend(block);
            return Ok(());
        }
        // A paragraph, or what its style or indentation makes of it.
        let start = *at;
        let indented = line.starts_with([' ', '\t']);
        *at += 1;
        while lines.get(*at).is_some_and(|line| !self.ends_text(line)) {
            *at += 1;
        }
        let part = &lines[start..*at];
        let verbatim = [
            "source",
            "listing",
            "literal",
            "stem",
            "latexmath",
            "asciimath",
        ];
        if verbatim.iter().any(|name| style.is(name)) || (indented && !style.is("normal")) {
            let indent = |line: &&str| line.len() - line.trim_start_matches([' ', '\t']).len();
            let indent = part.iter().map(indent).min().unwrap_or(0);
            let part: Vec<&str> = part.iter().map(|line| &line[indent..]).collect();
            out.push(code(&style, "", &part));
            return Ok(());
        }
        let part = part.iter().filter(|line| !is_comment(line));
        let part: Vec<&str> = part.map(|line| line.trim_start()).collect();
        let joined = part.join("\n");
        if style.is("verse") || style.is("quote") {
            let content = self.lines(&joined, style.is("verse"), depth)?;
            let quote = vec![Block::Paragraph(content)];
            return self.quote(quote, &style, depth, out);
        }
        let label = joined
            .split_once(": ")
            .filter(|(label, _)| LABELS.contains(label));
        let (label, body) = match label {
            Some((label, body)) => (Some(label), body),
            None => (LABELS.into_iter().find(|label| style.is(label)), &*joined),
        };
        let mut content = self.lines(body, style.option("hardbreaks"), depth)?;
        if let Some(label) = label {
            let start = [Inline::Strong(vec![text(&format!("{label}:"))]), text(" ")];
            content.splice(0..0, start);
        }
        if !content.is_empty() {
            out.push(Block::Paragraph(join(content)));
        }
        Ok(())
    }

    /// Whether a line ends the paragraph before it.
    fn ends_text(&self, line: &str) -> bool {
        line.is_empty()
            || fence(line).is_some()
            || (style_line(line).is_some() && line.len() > 2)
            || (!self.markers.is_empty() && (line == "+" || marker(line).is_some()))
    }

    fn lines(&mut self, text: &str, hard: bool, depth: u32) -> Result<Vec<Inline>> {
        let mut content = self.inlines(text, depth)?;
        if hard {
            for inline in &mut content {
                if *inline == Inline::SoftBreak {
                    *inline = Inline::HardBreak;
                }
            }
        }
        Ok(content)
    }

    fn quote(
        &mut self,
        mut blocks: Vec<Block>,
        style: &Style<'_>,
        depth: u32,
        out: &mut Vec<Block>,
    ) -> Result<()> {
        // `[quote, who, where]`
        let from = style.words.iter().skip(1).filter(|word| !word.is_empty());
        let from = from.map(|word| &**word).collect::<Vec<_>>().join(", ");
        if !from.is_empty() {
            let from = self.inlines(&format!("\u{2014} {from}"), depth)?;
            blocks.push(Block::Paragraph(from));
        }
        out.push(Block::Quote(blocks));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn fenced(
        &mut self,
        kind: Fence,
        line: &str,
        lines: &[&str],
        at: &mut usize,
        style: &Style<'_>,
        depth: u32,
        out: &mut Vec<Block>,
    ) -> Result<()> {
        let start = *at + 1;
        let closing = if kind == Fence::Markdown { "```" } else { line };
        let end = lines[start..].iter().position(|line| *line == closing);
        // One without an end takes all there is.
        let end = end.map_or(lines.len(), |end| start + end);
        *at = (end + 1).min(lines.len());
        let part = &lines[start..end];
        match kind {
            Fence::Comment => {}
            Fence::Csv => return Err(Error::UnsupportedFeature("adoc: CSV table")),
            Fence::Table => out.push(self.table(part, line.starts_with('!'), style, depth)?),
            Fence::Quote if style.is("verse") => {
                let content = self.lines(&part.join("\n"), true, depth)?;
                self.quote(vec![Block::Paragraph(content)], style, depth, out)?;
            }
            Fence::Quote => {
                let blocks = self.blocks(part, depth + 1)?;
                self.quote(blocks, style, depth, out)?;
            }
            Fence::Pass
                if !["stem", "latexmath", "asciimath"]
                    .iter()
                    .any(|n| style.is(n)) =>
            {
                // HTML for the page: the document model keeps it as text.
                let mut content = Vec::new();
                for line in part.iter().filter(|line| !line.is_empty()) {
                    if !content.is_empty() {
                        content.push(Inline::SoftBreak);
                    }
                    content.push(text(line.trim_start()));
                }
                if !content.is_empty() {
                    out.push(Block::Paragraph(content));
                }
            }
            Fence::Group if ["source", "listing"].iter().any(|name| style.is(name)) => {
                out.push(code(style, "", part));
            }
            Fence::Group => {
                if let Some(label) = LABELS.into_iter().find(|label| style.is(label)) {
                    let label = Inline::Strong(vec![text(&format!("{label}:"))]);
                    out.push(Block::Paragraph(vec![label]));
                }
                let mut blocks = self.blocks(part, depth + 1)?;
                if style.is("quote") {
                    return self.quote(blocks, style, depth, out);
                }
                out.append(&mut blocks);
            }
            Fence::Listing | Fence::Literal | Fence::Pass | Fence::Markdown => {
                out.push(code(style, line.strip_prefix("```").unwrap_or(""), part));
            }
        }
        Ok(())
    }

    /// `image::address[...]` and the like; `None` for a line that is not one.
    fn block_macro(&mut self, line: &str, depth: u32) -> Result<Option<Option<Block>>> {
        let Some((name, rest)) = line.split_once("::") else {
            return Ok(None);
        };
        let known = ["image", "video", "audio", "toc"].contains(&name);
        let Some((target, inside)) = rest.split_once('[').filter(|_| known) else {
            return Ok(None);
        };
        let Some(inside) = inside.strip_suffix(']') else {
            return Ok(None);
        };
        if name == "toc" {
            return Ok(Some(None));
        }
        let mut content = Vec::new();
        let target = self.expand(target)?;
        if name != "image" {
            content.push(Inline::Link {
                content: vec![text(&target)],
                url: target,
                title: String::new(),
            });
            return Ok(Some(Some(Block::Paragraph(content))));
        }
        let inside = self.prepare(inside)?;
        for (name, value) in attributes(&inside) {
            if name.as_deref() == Some("title") {
                content.append(&mut self.parse(&value, depth)?);
                content.push(Inline::HardBreak);
            }
        }
        let image = self.image(&target, &inside, false, depth)?;
        content.push(image);
        Ok(Some(Some(Block::Paragraph(content))))
    }

    fn list(
        &mut self,
        lines: &[&str],
        at: &mut usize,
        style: &Style<'_>,
        depth: u32,
    ) -> Result<Block> {
        self.limits.check_data_depth(depth)?;
        let (own, number, _) = marker(lines[*at]).expect("the caller checked");
        self.markers.push(own);
        let mut items = Vec::new();
        let mut more = true;
        while more {
            self.count()?;
            let mut item = Vec::new();
            let line = lines[*at].trim_start();
            let (_, _, first) = marker(line).expect("checked");
            *at += 1;
            let mut words = vec![first];
            if first.is_empty() {
                words.clear();
                // What a term means may come after blank lines.
                let blank = lines[*at..]
                    .iter()
                    .take_while(|line| line.is_empty())
                    .count();
                let next = lines.get(*at + blank);
                if next.is_some_and(|line| !self.ends_text(line)) {
                    *at += blank;
                }
            }
            while let Some(line) = lines.get(*at).filter(|line| !self.ends_text(line)) {
                if !is_comment(line) {
                    words.push(line.trim_start());
                }
                *at += 1;
            }
            let mut content = self.inlines(&words.join("\n"), depth)?;
            if let (Marker::Term(_), Some((end, _))) = (own, term(line)) {
                let mut start = vec![Inline::Strong(self.inlines(line[..end].trim_end(), depth)?)];
                if !content.is_empty() {
                    start.push(Inline::HardBreak);
                }
                content.splice(0..0, start);
            }
            if !content.is_empty() {
                item.push(Block::Paragraph(content));
            }
            more = self.attached(lines, at, own, depth, &mut item)?;
            items.push(item);
        }
        self.markers.pop();
        let paragraph = |block: &&Block| matches!(block, Block::Paragraph(_));
        let simple = |block: &Block| matches!(block, Block::Paragraph(_) | Block::List { .. });
        let tight = items.iter().all(|item: &Vec<Block>| {
            item.iter().all(simple) && item.iter().filter(paragraph).count() <= 1
        });
        let start = style.named("start").and_then(|start| start.parse().ok());
        Ok(Block::List {
            start: match own {
                Marker::Bullet(..) | Marker::Term(_) => None,
                _ => Some(start.unwrap_or(number)),
            },
            tight,
            items,
        })
    }

    /// The blocks after an item's text that belong to it. Gives whether
    /// another item of the same list comes next.
    fn attached(
        &mut self,
        lines: &[&str],
        at: &mut usize,
        own: Marker,
        depth: u32,
        item: &mut Vec<Block>,
    ) -> Result<bool> {
        loop {
            let blank = lines[*at..]
                .iter()
                .take_while(|line| line.is_empty())
                .count();
            *at += blank;
            let Some(&line) = lines.get(*at) else {
                return Ok(false);
            };
            if line == "+" {
                // Each blank line before it leaves one more item.
                let leave = if blank > 0 { blank } else { self.leave };
                self.leave = 0;
                if leave > 0 && self.markers.len() > 1 {
                    self.leave = leave - 1;
                    return Ok(false);
                }
                *at += 1;
                self.block(lines, at, depth, item)?;
                continue;
            }
            if is_comment(line) {
                // After a blank line, it keeps two lists apart, and the lists
                // around this one too.
                if blank > 0 {
                    *at -= blank;
                    return Ok(false);
                }
                *at += 1;
                continue;
            }
            // Lines such as `[start=4]` may come before a list inside.
            let styles = lines[*at..]
                .iter()
                .take_while(|line| style_line(line).is_some());
            let styles = styles.count();
            match lines.get(*at + styles).and_then(|line| marker(line)) {
                Some((next, _, _)) if next == own && styles == 0 => return Ok(true),
                Some((next, _, _)) if !self.markers.contains(&next) => {
                    self.block(lines, at, depth, item)?;
                }
                None if blank > 0 && line.starts_with([' ', '\t']) => {
                    self.block(lines, at, depth, item)?;
                }
                _ => return Ok(false),
            }
        }
    }

    fn table(
        &mut self,
        lines: &[&str],
        inner: bool,
        style: &Style<'_>,
        depth: u32,
    ) -> Result<Block> {
        if style.named("format").is_some_and(|format| format != "psv") {
            return Err(Error::UnsupportedFeature("adoc: CSV table"));
        }
        let sign = if inner { '!' } else { '|' };
        let content = lines.join("\n");
        let cells = cells(&content, sign);
        let blank = |at: usize| lines.get(at).is_none_or(|line| line.is_empty());
        let header = style.option("header")
            || (!style.option("noheader") && !blank(0) && lines.len() > 1 && blank(1));
        let cols = style.named("cols").map(|cols| cols.split([',', ';']));
        let cols = cols.map(|cols| cols.map(column).collect::<Vec<_>>());
        // The columns `cols` lists, or else the cells of the first line.
        let columns = match &cols {
            Some(cols) => cols
                .iter()
                .fold(0usize, |columns, (times, _)| columns.saturating_add(*times)),
            None => {
                let first = content.len() - content.trim_start().len();
                let end = content[first..]
                    .find('\n')
                    .map_or(content.len(), |end| first + end);
                let first = cells.iter().filter(|cell| cell.start < end);
                first
                    .map(|cell| cell.times.saturating_mul(cell.wide))
                    .fold(0, usize::saturating_add)
            }
        };
        self.limits.check_data_nodes(columns as u64)?;
        let columns = columns.max(1);
        let mut align = Vec::new();
        for (times, side) in cols.unwrap_or_default() {
            align.extend(std::iter::repeat_n(side, times));
        }
        while align.last() == Some(&None) {
            align.pop();
        }
        let mut rows = Vec::new();
        let mut row: Vec<Vec<Inline>> = Vec::new();
        let mut spans = Vec::new();
        // For each column, how many more rows a cell above goes on for.
        let mut held = vec![0usize; columns];
        for cell in cells {
            let mut content = Vec::new();
            let text = cell.text.replace(&format!("\\{sign}"), &sign.to_string());
            for part in text
                .split("\n\n")
                .map(str::trim)
                .filter(|part| !part.is_empty())
            {
                if !content.is_empty() {
                    content.push(Inline::HardBreak);
                }
                content.append(&mut self.inlines(part, depth)?);
            }
            for copy in 0..cell.times {
                if copy > 0 {
                    // What a cell takes besides its text.
                    self.grow(cell.text.len() + 64)?;
                }
                self.fill(&mut rows, &mut row, &mut held)?;
                let mut content = content.clone();
                let wide = cell.wide.min(columns - row.len());
                if wide > 1 || cell.tall > 1 {
                    spans.push(Span {
                        row: rows.len(),
                        column: row.len(),
                        rows: cell.tall,
                        columns: wide,
                    });
                }
                for _ in 0..wide {
                    self.count()?;
                    held[row.len()] = cell.tall - 1;
                    row.push(std::mem::take(&mut content));
                }
                if row.len() == columns {
                    rows.push(std::mem::take(&mut row));
                }
            }
        }
        if !row.is_empty() {
            // All that goes on from above is in the last row too.
            let last = held.iter().rposition(|&rows| rows > 0);
            while last.is_some_and(|last| row.len() <= last) {
                self.count()?;
                row.push(Vec::new());
            }
            rows.push(row);
        }
        for span in &mut spans {
            span.rows = span.rows.min(rows.len() - span.row);
        }
        spans.retain(|span| span.rows > 1 || span.columns > 1);
        let mut table = Table::new(header, rows);
        (table.align, table.spans) = (align, spans);
        Ok(Block::Table(table))
    }

    /// Puts an empty cell where one from a row above goes on.
    fn fill(
        &mut self,
        rows: &mut Vec<Vec<Vec<Inline>>>,
        row: &mut Vec<Vec<Inline>>,
        held: &mut [usize],
    ) -> Result<()> {
        while held[row.len()] > 0 {
            self.count()?;
            held[row.len()] -= 1;
            row.push(Vec::new());
            if row.len() == held.len() {
                rows.push(std::mem::take(row));
            }
        }
        Ok(())
    }
}

/// Neighbouring texts as one.
pub(crate) fn join(content: Vec<Inline>) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::new();
    for inline in content {
        match (out.last_mut(), inline) {
            (Some(Inline::Text(before)), Inline::Text(text)) => before.push_str(&text),
            (_, inline) => out.push(inline),
        }
    }
    out
}

fn code(style: &Style<'_>, fence: &str, lines: &[&str]) -> Block {
    let language = style
        .words
        .get(1)
        .filter(|_| style.is("source") || style.is(""));
    let language = style.named("language").or(language.map(|word| &**word));
    let mut text = lines.join("\n");
    if !lines.is_empty() {
        text.push('\n');
    }
    Block::Code {
        info: language.unwrap_or(fence.trim()).to_owned(),
        text,
    }
}

struct Cell<'t> {
    /// Where its `|` is.
    start: usize,
    times: usize,
    wide: usize,
    tall: usize,
    text: &'t str,
}

fn cells(content: &str, sign: char) -> Vec<Cell<'_>> {
    let mut cells: Vec<Cell<'_>> = Vec::new();
    // Where the text of the cell being read starts.
    let mut from = 0;
    for (at, _) in content.match_indices(sign) {
        if content[..at].ends_with('\\') {
            continue;
        }
        let text = &content[from..at];
        // `2+` and the like come right before the `|`.
        let word = text.rsplit(char::is_whitespace).next().map_or(0, str::len);
        let word = text.len() - word;
        let spec = spec(&text[word..]);
        if let Some(cell) = cells.last_mut() {
            cell.text = if spec.is_some() { &text[..word] } else { text };
        }
        let (times, wide, tall) = spec.unwrap_or((1, 1, 1));
        from = at + 1;
        cells.push(Cell {
            start: at,
            times,
            wide,
            tall,
            text: "",
        });
    }
    if let Some(cell) = cells.last_mut() {
        cell.text = &content[from..];
    }
    cells
}

/// How many columns an entry of `cols` is for, and their alignment: `2*^.<1a`.
fn column(entry: &str) -> (usize, Option<Align>) {
    let entry = entry.trim();
    let (times, look) = match entry.split_once('*') {
        Some((times, look)) => (times.parse().unwrap_or(1), look),
        None => (1, entry),
    };
    let align = match look.chars().next() {
        Some('<') => Some(Align::Left),
        Some('^') => Some(Align::Center),
        Some('>') => Some(Align::Right),
        _ => None,
    };
    (times, align)
}

/// Copies, columns and rows from `3*`, `2+`, `.3+` or `2.3+`, alignment and
/// style after it.
fn spec(word: &str) -> Option<(usize, usize, usize)> {
    let numbers = word.len()
        - word
            .trim_start_matches(|c: char| c.is_ascii_digit() || c == '.')
            .len();
    let (count, mut rest) = word.split_at(numbers);
    let mut spans = (1, 1, 1);
    if let Some(after) = rest.strip_prefix('*') {
        spans.0 = count.parse().ok()?;
        rest = after;
    } else if let Some(after) = rest.strip_prefix('+') {
        let (wide, tall) = count.split_once('.').unwrap_or((count, ""));
        let number = |digits: &str| {
            if digits.is_empty() {
                Some(1)
            } else {
                digits.parse().ok()
            }
        };
        spans = (1, number(wide)?.max(1), number(tall)?.max(1));
        rest = after;
    } else if !count.is_empty() && count != "." {
        return None;
    }
    let rest = rest.trim_start_matches(['<', '>', '^', '.']);
    let style = matches!(rest, "" | "a" | "d" | "e" | "h" | "l" | "m" | "s" | "v");
    (style && !word.is_empty() || word.is_empty()).then_some(spans)
}

fn builtin(name: &str) -> Option<&'static str> {
    Some(match name {
        "empty" | "blank" => "",
        "sp" => " ",
        "nbsp" => "\u{a0}",
        "zwsp" => "\u{200b}",
        "wj" => "\u{2060}",
        "apos" => "&#39;",
        "quot" => "&#34;",
        "lsquo" => "\u{2018}",
        "rsquo" => "\u{2019}",
        "ldquo" => "\u{201c}",
        "rdquo" => "\u{201d}",
        "deg" => "\u{b0}",
        "plus" => "&#43;",
        "pp" | "cpp" if name == "pp" => "&#43;&#43;",
        "cpp" => "C&#43;&#43;",
        "brvbar" => "\u{a6}",
        "vbar" => "&#124;",
        "amp" => "&#38;",
        "lt" => "&#60;",
        "gt" => "&#62;",
        "startsb" => "&#91;",
        "endsb" => "&#93;",
        "caret" => "&#94;",
        "asterisk" => "&#42;",
        "tilde" => "&#126;",
        "backslash" => "&#92;",
        "backtick" => "&#96;",
        "two-colons" => "&#58;&#58;",
        "two-semicolons" => "&#59;&#59;",
        _ => return None,
    })
}
