//! Text into inlines. Asciidoctor runs a chain of replacements over a text;
//! this reads it once from left to right with the same rules for what opens
//! and closes a mark.

use primateria_core::{entities, picture::pixels, Inline, Result};

use crate::blocks::{attributes, join, name_reference, Parser};

/// Ends of marks known not to come any more, so that a text full of starts is
/// not searched to its end for each one.
type Missing = Vec<&'static str>;

/// Macros whose name stands before a target or right before the brackets.
const MACROS: [&str; 13] = [
    "link:",
    "mailto:",
    "xref:",
    "image:",
    "icon:",
    "kbd:",
    "btn:",
    "menu:",
    "footnote:",
    "footnoteref:",
    "anchor:",
    "indexterm:",
    "indexterm2:",
];
pub(crate) const SCHEMES: [&str; 5] = ["https://", "http://", "ftp://", "irc://", "file://"];

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where `end` is at or after `from`.
fn find(s: &str, from: usize, end: &'static str, missing: &mut Missing) -> Option<usize> {
    if missing.contains(&end) {
        return None;
    }
    let found = s.get(from..).and_then(|rest| rest.find(end));
    if found.is_none() {
        missing.push(end);
    }
    found.map(|at| from + at)
}

/// Where a `]` without a backslash is at or after `from`.
fn bracket(s: &str, from: usize, missing: &mut Missing) -> Option<usize> {
    let mut at = find(s, from, "]", missing)?;
    while s[from..at].ends_with('\\') {
        at = find(s, at + 1, "]", missing)?;
    }
    Some(at)
}

/// Where the brackets of a link close: an image in its text has its own.
fn link_end(s: &str, from: usize, missing: &mut Missing) -> Option<usize> {
    let mut at = from;
    loop {
        let end = bracket(s, at, missing)?;
        let image = s[at..end].split_once("image:");
        let image = image.and_then(|(_, rest)| rest.split_once('['));
        if image.is_none_or(|(target, _)| target.contains(' ')) {
            return Some(end);
        }
        at = end + 1;
    }
}

/// Where the mark `sign` closes: after something that is not a space, and not
/// before a letter or, for `` ` ``, a quote.
fn closing(s: &str, from: usize, sign: &'static str, missing: &mut Missing) -> Option<usize> {
    // A key of its own: a doubled mark is searched for with `find`.
    let key = match sign {
        "*" => "* end",
        "_" => "_ end",
        "`" => "` end",
        "#" => "# end",
        _ => "+ end",
    };
    if missing.contains(&key) {
        return None;
    }
    let mut at = from;
    while let Some(next) = s[at..].find(sign).map(|next| at + next) {
        let run = s[next..]
            .bytes()
            .take_while(|b| sign.as_bytes()[0] == *b)
            .count();
        let before = s[from..next].chars().next_back();
        let after = s[next + run..].chars().next();
        let quote = sign == "`" && matches!(after, Some('"' | '\''));
        let open = before.is_some_and(|c| !c.is_whitespace());
        if run == 1 && open && !after.is_some_and(is_word) && !quote {
            return Some(next);
        }
        at = next + run;
    }
    missing.push(key);
    None
}

/// Every ASCII sign and space of `text` as a reference, so that none of them
/// is read as a mark.
fn protect(text: &str, out: &mut String) {
    for c in text.chars() {
        if c.is_ascii() && !c.is_ascii_alphanumeric() && c != '\n' {
            out.push_str(&format!("&#{};", c as u32));
        } else {
            out.push(c);
        }
    }
}

/// `text` with its character references replaced.
fn decoded(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let (c, len) = entities::decode(rest).unwrap_or(("&".to_owned(), 1));
        out.push_str(&c);
        rest = &rest[len..];
    }
    out + rest
}

/// The text of `content` without its marks.
pub(crate) fn plain(content: &[Inline]) -> String {
    let mut out = String::new();
    for inline in content {
        match inline {
            Inline::Text(text) | Inline::Code(text) => out.push_str(text),
            Inline::Emphasis(inner) | Inline::Strong(inner) => out.push_str(&plain(inner)),
            Inline::Link { content, .. } => out.push_str(&plain(content)),
            Inline::Image { alt, .. } => out.push_str(&plain(alt)),
            _ => out.push(' '),
        }
    }
    out
}

/// An address in the document, or another document, as a link's address.
fn reference(target: &str) -> String {
    let target = decoded(target);
    if target.contains(['#', '/', '.']) {
        target
    } else {
        format!("#{target}")
    }
}

/// What a construct gives, and where it ends.
type Found = Option<(Vec<Inline>, usize)>;

impl Parser<'_> {
    pub(crate) fn inlines(&mut self, text: &str, depth: u32) -> Result<Vec<Inline>> {
        let text = self.prepare(text)?;
        self.parse(&text, depth)
    }

    /// Replaces attributes, and turns what is passed through as it is (`+a+`,
    /// `pass:[a]`, formulas) into references, which nothing below reads as
    /// marks.
    pub(crate) fn prepare(&mut self, text: &str) -> Result<String> {
        let mut out = String::with_capacity(text.len());
        let mut missing = Missing::new();
        let mut at = 0;
        let mut before = ' ';
        while let Some(c) = text[at..].chars().next() {
            let rest = &text[at..];
            let start = at;
            match c {
                '\\' if rest[1..].starts_with(['{', '+']) => {
                    protect(&rest[1..2], &mut out);
                    at += 2;
                }
                '{' => match name_reference(rest) {
                    Some(name) => match self.attribute(name)? {
                        Some(value) => {
                            out.push_str(&value);
                            at += name.len() + 2;
                        }
                        None => {
                            out.push('{');
                            at += 1;
                        }
                    },
                    None => {
                        out.push('{');
                        at += 1;
                    }
                },
                '+' | '$' => {
                    let run = rest.bytes().take_while(|b| *b == c as u8).count();
                    let open = !is_word(before) && !matches!(before, ';' | ':');
                    let end = match (c, run) {
                        ('+', 1) if open && !rest[1..].starts_with(char::is_whitespace) => {
                            closing(text, at + 1, "+", &mut missing).map(|end| (1, end))
                        }
                        ('+', 2) => find(text, at + 2, "++", &mut missing).map(|end| (2, end)),
                        ('+', 3) => find(text, at + 3, "+++", &mut missing).map(|end| (3, end)),
                        ('$', 2) => find(text, at + 2, "$$", &mut missing).map(|end| (2, end)),
                        _ => None,
                    };
                    if let Some((len, end)) = end.filter(|(len, end)| *end > start + len) {
                        protect(&text[start + len..end], &mut out);
                        at = end + len;
                    } else {
                        out.push_str(&rest[..run]);
                        at += run;
                    }
                }
                '`' if rest[1..].starts_with('+') => {
                    match find(text, at + 2, "+`", &mut missing).filter(|end| *end > start + 2) {
                        Some(end) => {
                            out.push('`');
                            protect(&text[start + 2..end], &mut out);
                            at = end + 1;
                        }
                        None => {
                            out.push('`');
                            at += 1;
                        }
                    }
                }
                'p' | 's' | 'l' | 'a' if !is_word(before) => {
                    let math = ["stem:[", "latexmath:[", "asciimath:["];
                    let math = math.into_iter().find(|name| rest.starts_with(name));
                    let pass = rest.strip_prefix("pass:").and_then(|rest| {
                        let subs = rest.find(|c: char| !c.is_ascii_lowercase() && c != ',')?;
                        rest[subs..].starts_with('[').then_some(subs)
                    });
                    let from = match (math, pass) {
                        (Some(name), _) => Some(at + name.len()),
                        (_, Some(subs)) => Some(at + "pass:".len() + subs + 1),
                        _ => None,
                    };
                    let end = from
                        .and_then(|from| bracket(text, from, &mut missing).map(|end| (from, end)));
                    if let Some((from, end)) = end {
                        let inside = text[from..end].replace("\\]", "]");
                        let subs = pass.map_or("", |subs| &rest[5..5 + subs]);
                        if math.is_some() {
                            out.push_str("``");
                            protect(&inside, &mut out);
                            out.push_str("``");
                        } else if subs.contains(['q', 'n', 'm', 'a']) {
                            out.push_str(&inside);
                        } else {
                            protect(&inside, &mut out);
                        }
                        at = end + 1;
                    } else {
                        out.push(c);
                        at += 1;
                    }
                }
                _ => {
                    out.push(c);
                    at += c.len_utf8();
                }
            }
            before = text[..at].chars().next_back().unwrap_or(' ');
        }
        Ok(out)
    }

    /// Reads a text that `prepare` has been over.
    pub(crate) fn parse(&mut self, s: &str, depth: u32) -> Result<Vec<Inline>> {
        if self.look {
            return Ok(Vec::new());
        }
        self.limits.check_data_depth(depth)?;
        let mut out = Vec::new();
        let mut text = String::new();
        let mut missing = Missing::new();
        // Up to where a macro's target was looked for in vain.
        let mut searched = 0;
        let mut at = 0;
        let mut before = None;
        while let Some(c) = s[at..].chars().next() {
            let rest = &s[at..];
            let start = at;
            let mut found = self.construct(s, at, before, &mut missing, &mut searched, depth)?;
            if c == '\\' && found.is_none() {
                let next = at + 1;
                self.look = true;
                let mark = self.construct(s, next, Some(c), &mut missing, &mut searched, depth);
                self.look = false;
                let mark = mark?;
                if let Some(sign) = rest[1..].chars().next().filter(|_| mark.is_some()) {
                    // What the backslash stands before is plain text.
                    let run = rest[1..].chars().take_while(|c| *c == sign && !is_word(*c));
                    let len = run.map(char::len_utf8).sum::<usize>().max(sign.len_utf8());
                    found = Some((vec![Inline::Text(rest[1..1 + len].to_owned())], next + len));
                }
            }
            if let Some((mut inlines, end)) = found {
                if !text.is_empty() {
                    out.push(Inline::Text(std::mem::take(&mut text)));
                }
                out.append(&mut inlines);
                at = end;
            } else if c == '\n' {
                // A `+` written as a reference is only a plus.
                let hard = text.ends_with(" +") && s[..at].ends_with('+');
                if hard {
                    text.pop();
                }
                text.truncate(text.trim_end_matches([' ', '\t']).len());
                if !text.is_empty() {
                    out.push(Inline::Text(std::mem::take(&mut text)));
                }
                out.push(if hard {
                    Inline::HardBreak
                } else {
                    Inline::SoftBreak
                });
                at += rest.len() - rest.trim_start_matches(['\n', ' ', '\t']).len();
            } else if let Some((c, len)) = entities::decode(rest).filter(|_| c == '&') {
                text.push_str(&c);
                at += len;
            } else if let Some((mut inlines, take, len)) = address(&text, rest) {
                text.truncate(text.len() - take);
                if !text.is_empty() {
                    out.push(Inline::Text(std::mem::take(&mut text)));
                }
                out.append(&mut inlines);
                at += len;
            } else {
                text.push(c);
                at += c.len_utf8();
            }
            before = s[start..at].chars().next_back();
        }
        if text.ends_with(" +") && s.ends_with('+') {
            text.truncate(text.len() - 2);
        }
        if !text.is_empty() {
            out.push(Inline::Text(text));
        }
        Ok(join(out))
    }

    fn construct(
        &mut self,
        s: &str,
        at: usize,
        before: Option<char>,
        missing: &mut Missing,
        searched: &mut usize,
        depth: u32,
    ) -> Result<Found> {
        let rest = &s[at..];
        let Some(c) = rest.chars().next() else {
            return Ok(None);
        };
        match c {
            '*' | '_' | '`' | '#' => self.mark(s, at, before, missing, depth),
            '[' => {
                if rest.starts_with("[[") {
                    let Some(end) = find(s, at + 2, "]]", missing) else {
                        return Ok(None);
                    };
                    let id = &s[at + 2..end];
                    // `[[[id]]]` is an entry in a list of books and shows.
                    let book = id.strip_prefix('[');
                    if let Some(id) = book.filter(|_| s[end..].starts_with("]]]")) {
                        let id = id.split(',').next_back().unwrap_or(id).trim();
                        let book = Inline::Text(format!("[{}]", decoded(id)));
                        return Ok(Some((vec![book], end + 3)));
                    }
                    let good = |c: char| is_word(c) || matches!(c, '-' | '.' | ':' | ',' | ' ');
                    let good = id.starts_with(is_word) && id.chars().all(good);
                    return Ok(good.then(|| (Vec::new(), end + 2)));
                }
                // `[.role]#text#`
                let Some(end) = find(s, at, "]", missing) else {
                    return Ok(None);
                };
                if end == at + 1 || !s[end + 1..].starts_with(['*', '_', '`', '#']) {
                    return Ok(None);
                }
                self.mark(s, end + 1, before, missing, depth)
            }
            '"' | '\'' if rest[1..].starts_with('`') => {
                let (end, quotes) = if c == '"' {
                    ("`\"", ["\u{201c}", "\u{201d}"])
                } else {
                    ("`'", ["\u{2018}", "\u{2019}"])
                };
                if before.is_some_and(is_word) {
                    return Ok(None);
                }
                let Some(end) = find(s, at + 2, end, missing).filter(|end| *end > at + 2) else {
                    return Ok(None);
                };
                let mut inner = self.parse(&s[at + 2..end], depth + 1)?;
                inner.insert(0, Inline::Text(quotes[0].to_owned()));
                inner.push(Inline::Text(quotes[1].to_owned()));
                Ok(Some((inner, end + 2)))
            }
            '^' | '~' => {
                let word = rest[1..].find(|n: char| n == c || n.is_whitespace());
                let Some(len) = word.filter(|len| *len > 0 && rest[1 + len..].starts_with(c))
                else {
                    return Ok(None);
                };
                let inner = self.parse(&rest[1..1 + len], depth + 1)?;
                Ok(Some((inner, at + len + 2)))
            }
            '(' if rest.starts_with("((") => {
                let hidden = rest.starts_with("(((");
                let (len, end) = if hidden { (3, ")))") } else { (2, "))") };
                let Some(end) = find(s, at + len, end, missing).filter(|end| *end > at + len)
                else {
                    return Ok(None);
                };
                let inner = if hidden {
                    Vec::new()
                } else {
                    self.parse(&s[at + len..end], depth + 1)?
                };
                Ok(Some((inner, end + len)))
            }
            '<' if rest.starts_with("<<") => {
                let open = |c: char| is_word(c) || matches!(c, '#' | '.' | '/');
                let Some(end) = find(s, at + 2, ">>", missing) else {
                    return Ok(None);
                };
                let inside = &s[at + 2..end];
                if !inside.starts_with(open) {
                    return Ok(None);
                }
                let (id, text) = inside.split_once(',').unwrap_or((inside, ""));
                let content = self.parse(text.trim(), depth + 1)?;
                Ok(Some((vec![link(reference(id), content, "")], end + 2)))
            }
            '<' => {
                let scheme = SCHEMES.iter().any(|scheme| rest[1..].starts_with(scheme));
                let len = rest.find(|c: char| c == '>' || c.is_whitespace());
                let Some(len) = len.filter(|len| scheme && rest[*len..].starts_with('>')) else {
                    return Ok(None);
                };
                let url = decoded(&rest[1..len]);
                Ok(Some((vec![link(url, Vec::new(), "")], at + len + 1)))
            }
            _ if c.is_ascii_lowercase() => self.named(s, at, before, missing, searched, depth),
            _ => Ok(None),
        }
    }

    /// Bold, italic, code and highlighted text.
    fn mark(
        &mut self,
        s: &str,
        at: usize,
        before: Option<char>,
        missing: &mut Missing,
        depth: u32,
    ) -> Result<Found> {
        let rest = &s[at..];
        let (one, two) = match rest.as_bytes()[0] {
            b'*' => ("*", "**"),
            b'_' => ("_", "__"),
            b'`' => ("`", "``"),
            _ => ("#", "##"),
        };
        let mut inside = None;
        if rest.starts_with(two) {
            let first = rest[2..].chars().next().map_or(1, char::len_utf8);
            inside = find(s, at + 2 + first, two, missing).map(|end| (at + 2, end, end + 2));
        }
        let free = |c: char| {
            let quote = one == "`" && matches!(c, '"' | '\'' | '`');
            !is_word(c) && !matches!(c, ';' | ':' | '}') && !quote
        };
        let open = before.is_none_or(free) && !rest[1..].starts_with(char::is_whitespace);
        if inside.is_none() && open && !rest.starts_with(two) {
            inside = closing(s, at + 1, one, missing).map(|end| (at + 1, end, end + 1));
        }
        let Some((from, to, end)) = inside else {
            return Ok(None);
        };
        let inner = self.parse(&s[from..to], depth + 1)?;
        let inline = match one {
            "*" => Inline::Strong(inner),
            "_" => Inline::Emphasis(inner),
            "`" => Inline::Code(plain(&inner)),
            _ => return Ok(Some((inner, end))),
        };
        Ok(Some((vec![inline], end)))
    }

    /// Links, images and the other macros.
    fn named(
        &mut self,
        s: &str,
        at: usize,
        before: Option<char>,
        missing: &mut Missing,
        searched: &mut usize,
        depth: u32,
    ) -> Result<Found> {
        let rest = &s[at..];
        if let Some(scheme) = SCHEMES.iter().find(|scheme| rest.starts_with(**scheme)) {
            if before.is_some_and(is_word) {
                return Ok(None);
            }
            let stop = |c: char| c.is_whitespace() || matches!(c, '[' | ']' | '<' | '>' | '`');
            let len = rest.find(stop).unwrap_or(rest.len());
            if len > scheme.len() && rest[len..].starts_with('[') {
                if let Some(end) = link_end(s, at + len + 1, missing) {
                    let inside = &s[at + len + 1..end];
                    let link = self.link(&rest[..len], inside, false, depth)?;
                    return Ok(Some((vec![link], end + 1)));
                }
            }
            let trimmed = |url: &str| {
                url.trim_end_matches([',', '.', '?', '!', ')', ':', '"', '\''])
                    .len()
            };
            let mut len = trimmed(&rest[..len]);
            // A `;` is part of the address only as the end of a reference.
            while rest[..len].ends_with(';') && !ends_in_reference(&rest[..len]) {
                len = trimmed(&rest[..len - 1]);
            }
            let good = len > scheme.len();
            return Ok(good.then(|| (vec![link(decoded(&rest[..len]), Vec::new(), "")], at + len)));
        }
        let Some(name) = MACROS.iter().find(|name| rest.starts_with(**name)) else {
            return Ok(None);
        };
        let from = at + name.len();
        if from < *searched {
            return Ok(None);
        }
        let len = s[from..].find(|c: char| c.is_whitespace() || c == '[');
        let len = len.unwrap_or(s.len() - from);
        if !s[from + len..].starts_with('[') {
            *searched = from + len;
            return Ok(None);
        }
        let target = &s[from..from + len];
        let first = from + len + 1;
        let end = match *name {
            "image:" => bracket(s, first, missing),
            _ => link_end(s, first, missing),
        };
        let Some(end) = end else {
            return Ok(None);
        };
        let inside = &s[first..end];
        let needs = [
            "link:", "mailto:", "xref:", "image:", "icon:", "menu:", "anchor:",
        ];
        if target.starts_with(':') || (target.is_empty() && needs.contains(name)) {
            return Ok(None);
        }
        let inlines = match *name {
            "link:" => vec![self.link(target, inside, false, depth)?],
            "mailto:" => vec![self.link(&s[at..from + len], inside, true, depth)?],
            "xref:" => {
                let content = self.parse(&inside.replace("\\]", "]"), depth + 1)?;
                vec![link(reference(target), content, "")]
            }
            "image:" => vec![self.image(target, inside, true, depth)?],
            "kbd:" | "btn:" => vec![Inline::Text(decoded(inside))],
            "menu:" => {
                let mut path = decoded(target);
                if !inside.is_empty() {
                    path = format!("{path} > {}", decoded(inside));
                }
                vec![Inline::Text(path)]
            }
            "footnote:" | "footnoteref:" => {
                // `footnoteref:[id,text]`; one without text points at another.
                let text = match inside.split_once(',') {
                    Some((_, text)) if *name == "footnoteref:" => text,
                    None if *name == "footnoteref:" => "",
                    _ => inside,
                };
                let mut note = self.parse(&text.trim().replace("\\]", "]"), depth + 1)?;
                if !note.is_empty() {
                    note.insert(0, Inline::Text(" (".to_owned()));
                    note.push(Inline::Text(")".to_owned()));
                }
                note
            }
            "indexterm2:" => self.parse(inside, depth + 1)?,
            "icon:" | "anchor:" | "indexterm:" => Vec::new(),
            _ => return Ok(None),
        };
        Ok(Some((inlines, end + 1)))
    }

    /// A link from what its brackets hold: a text, or a text and attributes.
    fn link(&mut self, target: &str, inside: &str, mail: bool, depth: u32) -> Result<Inline> {
        let inside = inside.replace("\\]", "]");
        let mut text = inside.clone();
        let mut title = String::new();
        if inside.contains('=') || (mail && inside.contains(',')) {
            let mut values = attributes(&inside).into_iter().enumerate();
            text.clear();
            for (at, (name, value)) in &mut values {
                match name.as_deref() {
                    None if at == 0 => text = value,
                    Some("title") => title = decoded(&value),
                    _ => {}
                }
            }
        }
        // A `^` at the end asks for a new window.
        let content = self.parse(text.trim_end_matches('^'), depth + 1)?;
        Ok(link(decoded(target), content, &title))
    }

    /// An image, inside of a link if it has one.
    pub(crate) fn image(
        &mut self,
        target: &str,
        inside: &str,
        titled: bool,
        depth: u32,
    ) -> Result<Inline> {
        let mut alt = Vec::new();
        let mut title = String::new();
        let (mut address, mut width, mut height) = (None, None, None);
        for (at, (name, value)) in attributes(&inside.replace("\\]", "]"))
            .into_iter()
            .enumerate()
        {
            match name.as_deref() {
                None if at == 0 => alt = self.parse(&value, depth + 1)?,
                Some("alt") => alt = self.parse(&value, depth + 1)?,
                Some("title") if titled => title = decoded(&value),
                Some("link") => address = Some(decoded(&value)),
                None if at == 1 => width = pixels(&value),
                Some("width") => width = pixels(&value),
                None if at == 2 => height = pixels(&value),
                Some("height") => height = pixels(&value),
                _ => {}
            }
        }
        let mut url = decoded(target);
        let whole = url.starts_with('/') || url.starts_with("data:") || url.contains("://");
        if let Some(folder) = self
            .attribute("imagesdir")?
            .filter(|dir| !dir.is_empty() && !whole)
        {
            url = format!("{}/{url}", folder.trim_end_matches('/'));
        }
        let image = Inline::Image {
            url,
            title,
            alt,
            width,
            height,
        };
        Ok(match address {
            Some(address) => link(address, vec![image], ""),
            None => image,
        })
    }
}

/// A link that shows its address if it has no text.
fn link(url: String, content: Vec<Inline>, title: &str) -> Inline {
    // An address may be wrapped like any other text.
    let url = url.replace('\n', " ");
    let mut content = join(unlinked(content));
    if content.is_empty() {
        let shown = url.strip_prefix("mailto:").unwrap_or(&url);
        content.push(Inline::Text(shown.trim_start_matches('#').to_owned()));
    }
    Inline::Link {
        url,
        title: title.to_owned(),
        content,
    }
}

/// A link's text, where another link is only text.
fn unlinked(content: Vec<Inline>) -> Vec<Inline> {
    let mut out = Vec::with_capacity(content.len());
    for inline in content {
        match inline {
            Inline::Link { content, .. } => out.extend(unlinked(content)),
            Inline::Emphasis(inner) => out.push(Inline::Emphasis(unlinked(inner))),
            Inline::Strong(inner) => out.push(Inline::Strong(unlinked(inner))),
            other => out.push(other),
        }
    }
    out
}

/// Whether the `;` at the end of `url` ends a character reference.
fn ends_in_reference(url: &str) -> bool {
    let start = url.rfind('&').filter(|start| url.len() - start < 12);
    start.is_some_and(|start| {
        entities::decode(&url[start..]).is_some_and(|(_, len)| start + len == url.len())
    })
}

/// A mail address around the `@` that `rest` starts with: the link, how much
/// of `text` before it is part of it, and its length in `rest`.
pub(crate) fn address(text: &str, rest: &str) -> Option<(Vec<Inline>, usize, usize)> {
    let host = rest.strip_prefix('@')?;
    let part = |c: char| is_word(c) || matches!(c, '.' | '%' | '+' | '-');
    let user = text.len() - text.trim_end_matches(part).len();
    let len = host.find(|c: char| !part(c)).unwrap_or(host.len());
    let host = host[..len].trim_end_matches(['.', '-']);
    let name = &text[text.len() - user..];
    let end = host.rsplit_once('.')?.1;
    let good = end.len() >= 2 && end.bytes().all(|b| b.is_ascii_alphabetic());
    let good = good && name.starts_with(is_word) && host.starts_with(is_word);
    let url = format!("mailto:{name}@{host}");
    good.then(|| (vec![link(url, Vec::new(), "")], user, 1 + host.len()))
}
