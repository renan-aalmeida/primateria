//! AsciiDoc encoder: a `Document` as AsciiDoc that Asciidoctor and the decoder
//! read back to the same text.

use std::collections::HashSet;

use primateria_core::table::end_at_header;
use primateria_core::{
    entities, Align, Block, EncodeOptions, Encoder, Error, Inline, Object, Result, Slot, Table,
};

use crate::blocks::{directive, LABELS};
use crate::inlines::{address, plain, SCHEMES};

/// Writes a `Document` as AsciiDoc, ending with one newline; an empty document
/// is empty output.
///
/// A sign that would be read as a mark is written as a character reference
/// (`&#42;`), and so are those Asciidoctor turns into another character, such
/// as `...`, `->` and `(C)`; an apostrophe is left for it to curl. What the
/// language has no way to write becomes the nearest thing: a list with blank
/// lines between its items one without, bold in bold just bold, rows shorter
/// than the widest are filled with empty cells, a merged cell of the header ends
/// there, a row with no cell of its own is left out, a line break in a heading is
/// a space, and an image inside of a link's text a link of its own.
///
/// Errors: `ClassMismatch` for a non-document object;
/// `UnsupportedFeature("adoc: unknown block")` or `("adoc: unknown inline")`
/// for a node kind added later.
#[derive(Debug, Default, Clone, Copy)]
pub struct AdocEncoder;

impl Encoder for AdocEncoder {
    fn encode(&self, obj: &Object<'_>, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let mut out = blocks(&obj.document()?.blocks, Place::default())?;
        if !out.is_empty() {
            out.push('\n');
        }
        Ok(out.into_bytes())
    }
}

/// What is around a block.
#[derive(Clone, Copy, Default)]
struct Place {
    /// Bullet and numbered lists around it, up to the nearest block with ends
    /// of its own.
    bullets: usize,
    numbers: usize,
    /// Blocks with ends around it.
    fences: usize,
    /// Whether one of them is an open block, which cannot hold another.
    open: bool,
    nested: bool,
}

/// What is around a text.
#[derive(Clone, Copy, Default)]
struct How {
    /// In a table's cell.
    cell: bool,
    /// In the brackets of a macro.
    brackets: bool,
    /// In brackets that hold more than a text, where commas and quotes count.
    values: bool,
    /// On one line.
    line: bool,
    strong: bool,
    emphasis: bool,
    /// An address.
    url: bool,
    /// Whether the text starts a paragraph.
    first: bool,
    /// The mark around it.
    outer: Option<char>,
}

fn blocks(blocks: &[Block], place: Place) -> Result<String> {
    let mut out = String::new();
    let mut after_list = false;
    for block in blocks {
        let text = block_text(block, place)?;
        if text.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        let list = matches!(block, Block::List { .. });
        if list && after_list {
            // Keeps it from going on with the list before.
            out.push_str("//-\n\n");
        }
        after_list = list;
        out.push_str(&text);
    }
    Ok(out)
}

fn block_text(block: &Block, place: Place) -> Result<String> {
    let inner = Place {
        fences: place.fences + 1,
        open: place.open,
        nested: true,
        ..Place::default()
    };
    Ok(match block {
        Block::Paragraph(content) => match &content[..] {
            [picture @ Inline::Image { url, title, .. }] if title.is_empty() && !url.is_empty() => {
                let mut out = String::from("image::");
                image(picture, "", "", How::default(), &mut out);
                out
            }
            _ => text(
                content,
                How {
                    first: true,
                    ..How::default()
                },
            )?,
        },
        Block::Heading { level, content } => {
            let how = How {
                line: true,
                ..How::default()
            };
            let mut title = text(content, how)?;
            if title.is_empty() {
                title.push_str("{empty}");
            }
            // Inside of a block a title does not start a section.
            let discrete = if place.nested { "[discrete]\n" } else { "" };
            format!(
                "{discrete}{} {title}",
                "=".repeat(usize::from((*level).clamp(1, 6)))
            )
        }
        Block::ThematicBreak => "'''".to_owned(),
        Block::Quote(content) => fenced("_".repeat(4 + place.fences), &blocks(content, inner)?),
        Block::Code { info, text } => code(info, text),
        Block::List { start, items, .. } => list(*start, items, place)?,
        Block::Table(content) => table(content)?,
        _ => return Err(Error::UnsupportedFeature("adoc: unknown block")),
    })
}

fn code(info: &str, text: &str) -> String {
    let mut out = String::new();
    let info = info.trim();
    if !info.is_empty() {
        // `{name}` would be replaced here.
        let info = info.replace('{', "\\{");
        if info.contains([',', '"', '\'', '=', ']', ' ']) {
            out = format!("[source,\"{}\"]\n", info.replace('"', "\\\""));
        } else {
            out = format!("[source,{info}]\n");
        }
    }
    let lines = text.lines().map(str::trim_end);
    let dashes = lines.clone().filter(|line| line.bytes().all(|b| b == b'-'));
    let fence = "-".repeat(dashes.map(|line| line.len() + 1).max().unwrap_or(0).max(4));
    out.push_str(&fence);
    out.push('\n');
    for line in lines {
        if directive(line).is_some() {
            out.push('\\');
        }
        out.push_str(line);
        out.push('\n');
    }
    out + &fence
}

fn list(start: Option<u64>, items: &[Vec<Block>], place: Place) -> Result<String> {
    let mut inner = Place {
        nested: true,
        ..place
    };
    let mut out = String::new();
    let marker = match start {
        None => {
            inner.bullets += 1;
            "*".repeat(inner.bullets)
        }
        Some(start) => {
            if start != 1 {
                out = format!("[start={start}]\n");
            }
            inner.numbers += 1;
            ".".repeat(inner.numbers)
        }
    };
    for (at, item) in items.iter().enumerate() {
        if at > 0 {
            out.push('\n');
        }
        let (first, rest) = match &item[..] {
            [Block::Paragraph(content), rest @ ..] => (text(content, How::default())?, rest),
            rest => (String::new(), rest),
        };
        let first = if first.is_empty() { "{empty}" } else { &first };
        out.push_str(&format!("{marker} {first}"));
        // Blocks are attached one by one, and a list can only come last: the
        // next block would belong to its last item.
        let list = |block: &Block| matches!(block, Block::List { .. });
        let lists = rest.iter().position(list).unwrap_or(rest.len());
        if rest.len() - lists <= 1 {
            for (at, block) in rest.iter().enumerate() {
                let part = block_text(block, inner)?;
                if part.is_empty() {
                } else if list(block) {
                    out.push_str(if at == 0 { "\n" } else { "\n\n" });
                    out.push_str(&part);
                } else {
                    out.push_str("\n+\n");
                    out.push_str(&part);
                }
            }
            continue;
        }
        let fence = if place.open {
            "=".repeat(4 + place.fences)
        } else {
            "--".to_owned()
        };
        let inside = Place {
            fences: place.fences + 1,
            open: true,
            nested: true,
            ..Place::default()
        };
        out.push_str("\n+\n");
        out.push_str(&fenced(fence, &blocks(rest, inside)?));
    }
    Ok(out)
}

/// `inner` between two lines of `fence`, or of another one if a line of
/// `inner` (in a code block) would end it.
fn fenced(mut fence: String, inner: &str) -> String {
    let lines: HashSet<&str> = inner.lines().map(str::trim_end).collect();
    while lines.contains(&*fence) {
        if fence == "--" {
            fence = "===".to_owned();
        }
        fence.push(fence.chars().next().unwrap_or('='));
    }
    format!("{fence}\n{inner}\n{fence}")
}

fn table(table: &Table) -> Result<String> {
    let columns = table.columns();
    if columns == 0 {
        return Ok(String::new());
    }
    let mut grid = table.grid();
    if table.header {
        end_at_header(&mut grid);
    }
    let covered = |slots: &Vec<Slot>| {
        slots.len() == columns && slots.iter().all(|slot| *slot == Slot::Covered)
    };
    // How many rows are written before each: Asciidoctor has no place for one with
    // no cell of its own.
    let mut before = vec![0];
    for slots in &grid {
        before.push(before[before.len() - 1] + usize::from(!covered(slots)));
    }
    let option = if table.header { "%header," } else { "" };
    let cols = if table.align.iter().any(Option::is_some) {
        let sign = |column| match table.align.get(column).copied().flatten() {
            Some(Align::Left) => "<",
            Some(Align::Center) => "^",
            Some(Align::Right) => ">",
            _ => "1",
        };
        (0..columns).map(sign).collect::<Vec<_>>().join(",")
    } else {
        format!("{columns}*")
    };
    let mut out = format!("[{option}cols=\"{cols}\"]\n|===");
    let how = How {
        cell: true,
        ..How::default()
    };
    // After a first line on its own, a blank one would make it a header.
    let first = grid[0]
        .iter()
        .filter(|slot| **slot != Slot::Covered)
        .count();
    let apart = first + (columns - grid[0].len()) > 1;
    for (at, (row, slots)) in table.rows.iter().zip(&grid).enumerate() {
        if before[at] == before[at + 1] {
            continue;
        }
        if at > 0 && apart {
            out.push('\n');
        }
        for column in 0..columns {
            let (rows, columns) = match slots.get(column) {
                Some(Slot::Covered) => continue,
                Some(Slot::Cell { rows, columns }) => (before[at + rows] - before[at], *columns),
                None => (1, 1),
            };
            out.push('\n');
            match (rows, columns) {
                (1, 1) => {}
                (1, _) => out.push_str(&format!("{columns}+")),
                (_, 1) => out.push_str(&format!(".{rows}+")),
                _ => out.push_str(&format!("{columns}.{rows}+")),
            }
            out.push('|');
            let cell = text(row.get(column).map_or(&[][..], |cell| cell), how)?;
            // `|===` would end the table.
            match cell.strip_prefix("===") {
                Some(rest) => out.push_str(&format!("&#61;=={rest}")),
                None => out.push_str(&cell),
            }
        }
    }
    Ok(out + "\n|===")
}

fn text(content: &[Inline], how: How) -> Result<String> {
    let mut out = String::new();
    inlines(content, how, &mut out)?;
    Ok(out.trim_matches([' ', '\t', '\n']).to_owned())
}

/// The first character of what an inline is written as, where it matters to
/// the mark before it.
fn first_char(inline: &Inline) -> Option<char> {
    match inline {
        Inline::Text(text) => text.chars().next(),
        Inline::Code(_) => Some('`'),
        Inline::Emphasis(_) => Some('_'),
        Inline::Strong(_) => Some('*'),
        Inline::Link { .. } | Inline::Image { .. } => Some('l'),
        _ => Some('\n'),
    }
}

/// Whether a mark written once is read as one next to `c`.
fn apart(c: Option<char>) -> bool {
    let joins = |c: char| c.is_alphanumeric() || "_;:}`\"'&".contains(c);
    !c.is_some_and(joins)
}

fn inlines(content: &[Inline], how: How, out: &mut String) -> Result<()> {
    for (at, inline) in content.iter().enumerate() {
        let rest = &content[at + 1..];
        let next = rest.iter().find_map(first_char).or(how.outer);
        let before = out.chars().next_back().or(how.outer);
        let once = apart(before) && apart(next);
        // Next to one of its own kind a mark is written twice, or `*a**b*`
        // would be bold as a whole.
        let sign = first_char(inline);
        let once = once && next != sign && !out.ends_with(|c| Some(c) == sign);
        match inline {
            Inline::Text(text) => escape(text, how, next, out),
            Inline::Code(text) if text.is_empty() => {}
            Inline::Code(text) => {
                let mut inner = String::new();
                let how = How {
                    first: false,
                    outer: Some('`'),
                    ..how
                };
                escape(text, how, Some('`'), &mut inner);
                let edge = |c: char| c.is_whitespace() || c == '`';
                // `+a+` is easier to read, where nothing around the text sees
                // into it: a table does, and the search for a list's terms.
                let exposed = text.contains(['+', '\n', '\r', '\t'])
                    || text.starts_with(edge)
                    || text.ends_with(edge)
                    || (how.cell && text.contains('|'))
                    || [":: ", ";; "].iter().any(|end| text.contains(end));
                if inner != *text && !exposed {
                    inner = format!("+{text}+");
                }
                let once = once && !text.starts_with(' ') && !text.ends_with(' ');
                let mark = if once { "`" } else { "``" };
                out.push_str(&format!("{mark}{inner}{mark}"));
            }
            Inline::Strong(inner) if how.strong => inlines(inner, how, out)?,
            Inline::Emphasis(inner) if how.emphasis => inlines(inner, how, out)?,
            Inline::Strong(inner) => {
                let how = How {
                    strong: true,
                    first: false,
                    outer: Some('*'),
                    ..how
                };
                marked(inner, how, "*", once, out)?;
            }
            Inline::Emphasis(inner) => {
                let how = How {
                    emphasis: true,
                    first: false,
                    outer: Some('_'),
                    ..how
                };
                marked(inner, how, "_", once, out)?;
            }
            Inline::Link {
                url,
                title,
                content,
            } => {
                if url.is_empty() {
                    inlines(content, how, out)?;
                } else if !bare(url, title, content, rest, how, before) {
                    link(url, title, content, how, out)?;
                } else {
                    out.push_str(url.strip_prefix("mailto:").unwrap_or(url));
                }
            }
            Inline::Image { url, .. } if !url.is_empty() => {
                out.push_str("image:");
                image(inline, "", "", how, out);
            }
            Inline::Image { alt, .. } => inlines(alt, how, out)?,
            Inline::SoftBreak | Inline::HardBreak => {
                out.truncate(out.trim_end_matches([' ', '\t']).len());
                let hard = *inline == Inline::HardBreak;
                if how.line || how.brackets {
                    out.push(' ');
                } else if !out.is_empty() && !out.ends_with('\n') && !rest.is_empty() {
                    out.push_str(if hard { " +\n" } else { "\n" });
                }
            }
            _ => return Err(Error::UnsupportedFeature("adoc: unknown inline")),
        }
    }
    Ok(())
}

/// `content` between marks, spaces at its ends left outside of them.
fn marked(content: &[Inline], how: How, mark: &str, once: bool, out: &mut String) -> Result<()> {
    let mut inner = String::new();
    inlines(content, how, &mut inner)?;
    let space = [' ', '\t', '\n'];
    let core = inner.trim_matches(space);
    if inner.starts_with(space) && !out.is_empty() && !out.ends_with(space) {
        out.push(' ');
    }
    if core.is_empty() {
        return Ok(());
    }
    let mark = if once { mark } else { &mark.repeat(2) };
    out.push_str(&format!("{mark}{core}{mark}"));
    if inner.ends_with(space) {
        out.push(' ');
    }
    Ok(())
}

/// Whether a link shows its address, and what is around it leaves the address
/// as it is without brackets.
fn bare(
    url: &str,
    title: &str,
    content: &[Inline],
    rest: &[Inline],
    how: How,
    before: Option<char>,
) -> bool {
    let [Inline::Text(shown)] = content else {
        return false;
    };
    let known = match url.strip_prefix("mailto:") {
        Some(mail) => {
            let at = mail.find('@').unwrap_or(0);
            let whole = address(&mail[..at], &mail[at..]);
            shown == mail
                && whole.is_some_and(|(_, user, host)| user == at && at + host == mail.len())
        }
        None => shown == url && SCHEMES.iter().any(|scheme| url.starts_with(scheme)),
    };
    let mut written = String::new();
    escape(url, How { url: true, ..how }, None, &mut written);
    let end = |rest: &[Inline]| {
        matches!(
            rest.first(),
            None | Some(Inline::SoftBreak | Inline::HardBreak)
        )
    };
    let free = match rest.first() {
        Some(Inline::Text(text)) => {
            let text = text.trim_start_matches(['.', ',', '!', '?', ')']);
            text.starts_with(' ') || (text.is_empty() && end(&rest[1..]))
        }
        _ => end(rest),
    };
    let ends = url.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '/');
    known
        && title.is_empty()
        && written == url
        && ends
        && free
        && how.outer.is_none()
        && matches!(before, None | Some(' ' | '\n' | '('))
}

fn link(url: &str, title: &str, content: &[Inline], how: How, out: &mut String) -> Result<()> {
    // An image has a link of its own instead.
    let is_image = |i: &Inline| matches!(i, Inline::Image { url, .. } if !url.is_empty());
    if let Some(at) = content
        .iter()
        .position(is_image)
        .filter(|_| content.len() > 1)
    {
        for part in [&content[..at], &content[at..=at], &content[at + 1..]] {
            if part
                .iter()
                .all(|i| plain(std::slice::from_ref(i)).trim().is_empty() && !is_image(i))
            {
                inlines(part, how, out)?;
            } else {
                link(url, title, part, how, out)?;
            }
        }
        return Ok(());
    }
    if let [picture] = content {
        if is_image(picture) {
            out.push_str("image:");
            image(picture, title, url, how, out);
            return Ok(());
        }
    }
    let mail = url.starts_with("mailto:");
    let inside = How {
        brackets: true,
        values: mail || !title.is_empty(),
        first: false,
        outer: Some('['),
        ..how
    };
    let mut inner = String::new();
    // The address shows by itself, but its spaces as `%20`.
    if !matches!(content, [Inline::Text(text)] if text == url && !url.contains(char::is_whitespace))
    {
        inlines(content, inside, &mut inner)?;
    }
    let before = out.chars().next_back().or(how.outer);
    let known = SCHEMES.iter().any(|scheme| url.starts_with(scheme)) && apart(before);
    if !known && !mail {
        out.push_str("link:");
    }
    escape(
        url,
        How {
            url: true,
            ..inside
        },
        Some('['),
        out,
    );
    out.push('[');
    out.push_str(inner.trim());
    value("title", title, inside, out);
    out.push(']');
    Ok(())
}

/// What comes after `image:`.
/// What comes after `image:` for an image, in a link to `link` with `title`.
fn image(image: &Inline, title: &str, link: &str, how: How, out: &mut String) {
    let Inline::Image {
        url,
        title: own,
        alt,
        width,
        height,
    } = image
    else {
        return;
    };
    let title = if own.is_empty() { title } else { own };
    let inside = How {
        brackets: true,
        values: true,
        first: false,
        outer: Some('['),
        ..how
    };
    escape(
        url,
        How {
            url: true,
            ..inside
        },
        Some('['),
        out,
    );
    out.push('[');
    let mut inner = String::new();
    escape(plain(alt).trim(), inside, Some('['), &mut inner);
    out.push_str(&inner);
    for (name, side) in [("width", width), ("height", height)] {
        if let Some(side) = side {
            out.push_str(&format!(",{name}={side}"));
        }
    }
    value("title", title, inside, out);
    value(
        "link",
        link,
        How {
            url: true,
            ..inside
        },
        out,
    );
    out.push(']');
}

/// `,name="value"`, if there is a value.
fn value(name: &str, value: &str, how: How, out: &mut String) {
    if !value.is_empty() {
        out.push_str(&format!(",{name}=\""));
        escape(value, how, Some('"'), out);
        out.push('"');
    }
}

fn escape(text: &str, how: How, next: Option<char>, out: &mut String) {
    let starts = if out.is_empty() {
        how.first
    } else {
        out.ends_with('\n')
    };
    let text = if starts {
        text.trim_start_matches([' ', '\t'])
    } else {
        text
    };
    let chars: Vec<char> = text.chars().collect();
    let start = if starts { line_start(&chars) } else { None };
    for (at, &c) in chars.iter().enumerate() {
        let before = out.chars().next_back().or(how.outer);
        if how.url && c.is_whitespace() {
            out.push_str("%20");
        } else if matches!(c, '\n' | '\r') {
            out.push(' ');
        } else if start == Some(at) || is_mark(&chars, at, before, next, how) {
            out.push_str(&format!("&#{};", c as u32));
        } else {
            out.push(c);
        }
    }
}

/// Which character to write as a reference so that a line that starts with
/// `chars` is text and not the start of a block.
fn line_start(chars: &[char]) -> Option<usize> {
    let (first, second) = (*chars.first()?, chars.get(1).copied());
    let space = |c: Option<char>| c.is_none_or(char::is_whitespace);
    let whole = match first {
        '=' | '#' | '.' | '+' | '[' | ':' | '<' => true,
        '-' => space(second) || chars.iter().all(|c| *c == '-'),
        '\u{2022}' => space(second),
        '/' | '\'' => second == Some(first),
        '|' | '!' | ',' => second == Some('='),
        _ => false,
    };
    if whole {
        return Some(0);
    }
    let word = chars
        .iter()
        .take(10)
        .take_while(|c| c.is_ascii_alphanumeric())
        .count();
    let text: String = chars[..word].iter().collect();
    if !space(chars.get(word + 1).copied()) {
        return None;
    }
    let digits = text.bytes().all(|b| b.is_ascii_digit());
    let marker = match chars.get(word)? {
        '.' => digits || word == 1,
        ')' => text.chars().all(|c| "ivxlcdmIVXLCDM".contains(c)),
        ':' => LABELS.contains(&&*text),
        _ => false,
    };
    (marker && word > 0).then_some(word)
}

/// Whether `chars[at]` could be read as something other than itself.
fn is_mark(chars: &[char], at: usize, before: Option<char>, next: Option<char>, how: How) -> bool {
    let c = chars[at];
    let last = at + 1 == chars.len();
    let after = chars.get(at + 1).copied().or(next);
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let blank = |c: Option<char>| matches!(c, Some(' ' | '\t'));
    let ends = |c: Option<char>| c.is_none_or(char::is_whitespace);
    let ahead = |text: &str| {
        text.chars()
            .eq(chars[at..].iter().copied().take(text.len()))
    };
    let between = (word(before) && word(after)) || (blank(before) && blank(after));
    match c {
        '*' | '_' | '+' => !between,
        '`' | '\\' => true,
        // Only what could close a mark: then none is ever read.
        '#' => before == Some('#') || after == Some('#') || (!ends(before) && !word(after)),
        '^' | '~' => {
            let mut rest = chars[at + 1..].iter();
            match rest.find(|n| **n == c || n.is_whitespace()) {
                Some(n) => *n == c,
                None => !how.url && !ends(next),
            }
        }
        '$' => before == Some('$'),
        '{' => word(after) || after == Some('_') || (last && !ends(next)),
        '[' => how.url || before == Some('[') || after == Some('['),
        ']' => how.brackets || (last && matches!(next, Some('*' | '_' | '`'))),
        '<' => how.url || matches!(after, Some('<' | '-' | '=')) || (last && !ends(next)),
        '>' => how.url || matches!(before, Some('-' | '=')),
        '|' => how.cell,
        '&' => {
            let rest: String = chars[at..].iter().take(40).collect();
            entities::decode(&rest).is_some()
        }
        '(' => after == Some('(') || ahead("(C)") || ahead("(R)") || ahead("(TM)"),
        // `image::` starts a block.
        ':' if how.url => at == 0,
        ':' => {
            let start: String = chars[at.saturating_sub(12)..at].iter().collect();
            let names = [
                "link",
                "mailto",
                "xref",
                "image",
                "icon",
                "kbd",
                "btn",
                "menu",
                "footnote",
                "footnoteref",
                "anchor",
                "indexterm",
                "indexterm2",
                "pass",
                "stem",
                "latexmath",
                "asciimath",
                "video",
                "audio",
                "toc",
                "include",
                "ifdef",
                "ifndef",
                "ifeval",
                "endif",
            ];
            ahead("://")
                || after == Some('[')
                || (before == Some(':') && ends(chars.get(at + 1).copied()))
                || (!ends(after) && names.iter().any(|name| start.ends_with(name)))
        }
        ';' => before == Some(';') && ends(chars.get(at + 1).copied()),
        '@' => !how.url && word(before) && word(after),
        '.' => at >= 2 && chars[at - 1] == '.' && chars[at - 2] == '.',
        '-' => {
            let pair = at >= 1 && chars[at - 1] == '-' && after != Some('-');
            let first = at.checked_sub(2).map(|at| chars[at]);
            pair && first != Some('-') && !(ends(first) && word(after))
        }
        '=' => how.brackets && !how.url,
        ',' => how.values && !how.url,
        '"' => how.values || how.url || (last && next == Some('`')),
        '\'' => (how.values && !word(before)) || (last && next == Some('`')),
        _ => c.is_whitespace() && !blank(Some(c)) && (at == 0 || last),
    }
}
