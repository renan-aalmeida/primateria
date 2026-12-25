//! Lines of text into paragraphs, headings, lists and code.
//!
//! Lines stay in the order the pages show them, which producers write in
//! reading order, columns and wrapped table cells included.

use std::collections::{BTreeMap, HashMap, HashSet};

use primateria_core::table::TableBuilder;
use primateria_core::{Block, Inline, Limits, Result};

use crate::content::{Line, Text, GUTTER};
use crate::font::Style;
use crate::tables::{self, Item, Slot, Table};

/// Text this much larger than the body's is a heading.
const HEADING: f64 = 1.15;
const MAX_HEADING_CHARS: usize = 300;
/// Lists nest this deep; deeper items stay at this level.
const MAX_LISTS: usize = 8;

/// How a line goes on from the one before it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Joint {
    /// The same sentence, wrapped.
    Wrap,
    /// A line of its own in the same paragraph, as in an address.
    Break,
    Paragraph,
}

struct Marker {
    /// `None` for a bullet.
    number: Option<u64>,
    x: f64,
    text_x: f64,
}

/// Lines set close together.
struct Group {
    lines: Vec<(Joint, Line)>,
    marker: Option<Marker>,
    mono: bool,
    heading: bool,
}

impl Group {
    fn first(&self) -> &Line {
        &self.lines[0].1
    }

    fn last(&self) -> &Line {
        &self.lines[self.lines.len() - 1].1
    }
}

/// Sizes to a tenth of a point.
fn size_key(size: f64) -> i64 {
    (size * 10.0).round() as i64
}

fn same_size(a: &Line, b: &Line) -> bool {
    (a.size - b.size).abs() < 0.05 * a.size.max(b.size)
}

fn most_common<K: Copy + Ord>(counts: &BTreeMap<K, usize>) -> Option<(K, usize)> {
    // Of equal counts the first, which is the smallest key.
    let best = counts.iter().rev().max_by_key(|(_, &count)| count)?;
    Some((*best.0, *best.1))
}

/// What the document's text looks like in general.
struct Norms {
    body: i64,
    body_mono: bool,
    /// Line spacing per size, in multiples of the size.
    spacing: HashMap<i64, f64>,
    /// Where each page's lines end.
    right: HashMap<usize, f64>,
}

/// How far below `a` the line `b` is, if it can go on from it: the same page
/// and size, a few lines down at most, and in the same column.
fn drop_between(a: &Line, b: &Line) -> Option<f64> {
    let drop = a.y - b.y;
    let near = drop > 0.0 && drop < 3.0 * a.size;
    // The lines of code need not be under each other.
    let code = |line: &Line| line.runs.iter().all(|run| run.style.mono);
    let overlap = a.x0 < b.x1 && b.x0 < a.x1 || code(a) && code(b);
    (b.follows(a) && same_size(a, b) && near && overlap).then_some(drop)
}

impl Norms {
    fn of(lines: &[Line]) -> Norms {
        let mut sizes: BTreeMap<i64, usize> = BTreeMap::new();
        let mut right: HashMap<usize, f64> = HashMap::new();
        let (mut mono, mut all) = (0, 0);
        for line in lines {
            for run in &line.runs {
                let chars = run.text.chars().count();
                all += chars;
                mono += if run.style.mono { chars } else { 0 };
                *sizes.entry(size_key(line.size)).or_default() += chars;
            }
            let right = right.entry(line.page).or_insert(line.x1);
            *right = right.max(line.x1);
        }
        let mut drops: HashMap<i64, BTreeMap<i64, usize>> = HashMap::new();
        for pair in lines.windows(2) {
            if let Some(drop) = drop_between(&pair[0], &pair[1]) {
                let drops = drops.entry(size_key(pair[0].size)).or_default();
                *drops
                    .entry((drop / pair[0].size * 20.0).round() as i64)
                    .or_default() += 1;
            }
        }
        let spacing = drops.iter().filter_map(|(&size, drops)| {
            let (drop, count) = most_common(drops)?;
            // A few lines far apart are more likely short paragraphs than wide spacing.
            let most = if count < 5 { 1.5 } else { 2.6 };
            Some((size, (drop as f64 / 20.0).min(most)))
        });
        Norms {
            body: most_common(&sizes).map_or(0, |(size, _)| size),
            // Not a text with much code: one all in a fixed width.
            body_mono: mono * 5 > all * 4,
            spacing: spacing.collect(),
            right,
        }
    }

    fn spacing(&self, line: &Line) -> f64 {
        let spacing = self.spacing.get(&size_key(line.size));
        spacing.copied().unwrap_or(1.2) * line.size
    }

    fn is_heading(&self, line: &Line) -> bool {
        line.size * 10.0 >= self.body as f64 * HEADING
    }

    /// Code, with the number of its line or without.
    fn is_code(&self, line: &Line) -> bool {
        let digits = |text: &str| text.chars().all(|c| c.is_ascii_digit() || c == ' ');
        let number = line.runs.len() > 1 && digits(&line.runs[0].text);
        let mut code = line.runs[usize::from(number)..].iter();
        !self.body_mono && code.all(|run| run.style.mono)
    }

    fn is_mono(&self, line: &Line) -> bool {
        !self.body_mono && line.runs.iter().all(|run| run.style.mono)
    }
}

/// Whether `b`'s first word would have fit on `a`, whose neighbours reach
/// `right`: then the line was ended on purpose.
pub(crate) fn ends_early(a: &Line, b: &Line, right: f64) -> bool {
    a.x1 + 0.25 * a.size + (b.first_word.0 - b.x0) < right - 0.3 * a.size
}

/// Whether `text` breaks off at the dash of `non-ASCII` or `2019–2021`, not at
/// one between spaces.
fn ends_in_dash(text: &str) -> bool {
    let mut end = text.chars().rev();
    matches!(end.next(), Some('-' | '‐' | '–' | '—'))
        && end.next().is_some_and(char::is_alphanumeric)
}

/// The list marker `line` starts with. `sure` is false for one that a wrapped
/// sentence can start with too: a dash, or a number such as `1988.`.
fn marker(line: &Line, in_list: bool) -> Option<(Marker, bool)> {
    let text = line.text();
    let word = text.split_whitespace().next()?;
    let text_x = line.first_word.1?;
    let gap = (text_x - line.first_word.0) / line.size;
    let digits = word.trim_start_matches('(').trim_end_matches(['.', ')']);
    let mut chars = word.chars();
    let (number, sure) = match (chars.next()?, chars.next()) {
        ('•' | '◦' | '▪' | '▫' | '■' | '□' | '●' | '○' | '‣' | '⁃' | '∙' | '·', None) => {
            (None, true)
        }
        // Symbol and Wingdings bullets.
        ('\u{E000}'..='\u{F8FF}', None) => (None, true),
        // Word's second level is an `o` of Courier New.
        ('o', None) if in_list && gap > 0.6 => (None, true),
        ('-' | '–' | '—' | '*', None) => (None, false),
        _ if digits.len() < word.len()
            && (1..=3).contains(&digits.len())
            && digits.bytes().all(|b| b.is_ascii_digit()) =>
        {
            (Some(digits.parse().ok()?), false)
        }
        _ => return None,
    };
    let x = line.x0;
    Some((Marker { number, x, text_x }, sure))
}

/// Lines this far back are looked at for the place of a line shown late.
const LOOK_BACK: usize = 400;

/// Moves lines that a page shows after the ones below them back between their
/// neighbours. Browsers print boxes that scroll, such as code, last.
fn reorder(lines: Vec<Line>) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::with_capacity(lines.len());
    for line in lines {
        // Neighbours in one column, not cells whose text sticks out a little.
        let overlap = |other: &Line| {
            let shared = other.x1.min(line.x1) - other.x0.max(line.x0);
            shared > 0.5 * (other.x1 - other.x0).min(line.x1 - line.x0)
        };
        let above = |other: &Line| other.y > line.y + 0.9 * line.size;
        let below = |other: &Line| other.y < line.y - 0.9 * line.size;
        let back = out
            .iter()
            .rev()
            .take(LOOK_BACK)
            .take_while(|other| line.follows(other));
        let first = out.len() - back.count();
        let place = (first + 1..out.len()).rev().find(|&i| {
            let (before, after) = (&out[i - 1], &out[i]);
            above(before) && below(after) && overlap(before) && overlap(after)
        });
        out.insert(place.unwrap_or(out.len()), line);
    }
    out
}

fn group(lines: Vec<Line>, norms: &Norms) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for line in lines {
        let previous = groups.last();
        let close = previous.is_some_and(|group| {
            let drop = drop_between(group.last(), &line);
            drop.is_some_and(|drop| drop < 1.25 * norms.spacing(&line))
        });
        let heading = norms.is_heading(&line);
        let mono = norms.is_mono(&line);
        let list = groups
            .iter()
            .rev()
            .take(4)
            .find_map(|group| group.marker.as_ref());
        let marker = marker(&line, list.is_some()).filter(|(marker, sure)| {
            let goes_on = list.is_some_and(|list| {
                (list.x - marker.x).abs() < line.size && list.number.map(|n| n + 1) == marker.number
            });
            let right = norms.right.get(&line.page).copied().unwrap_or(0.0);
            let fresh = !close
                || previous.is_none_or(|group| {
                    group.last().columns || ends_early(group.last(), &line, right)
                });
            !heading && !mono && (*sure || goes_on || fresh)
        });
        let marker = marker.map(|(marker, _)| marker);
        match groups.last_mut() {
            Some(group)
                if close && marker.is_none() && group.mono == mono && group.heading == heading =>
            {
                group.lines.push((Joint::Wrap, line));
            }
            _ => groups.push(Group {
                lines: vec![(Joint::Paragraph, line)],
                marker,
                mono,
                heading,
            }),
        }
    }
    for group in groups
        .iter_mut()
        .filter(|group| !group.heading && !group.mono)
    {
        let page_right = norms.right.get(&group.first().page).copied();
        set_joints(group, page_right.unwrap_or(0.0));
    }
    groups
}

fn set_joints(group: &mut Group, page_right: f64) {
    let lines = &mut group.lines;
    // A list item's first line starts at its marker, left of the others.
    let skip = usize::from(group.marker.is_some());
    let left = lines
        .iter()
        .skip(skip)
        .map(|(_, line)| line.x0)
        .fold(f64::INFINITY, f64::min);
    let right = lines
        .iter()
        .map(|(_, line)| line.x1)
        .fold(f64::NEG_INFINITY, f64::max);
    let indented = |line: &Line| line.x0 > left + 0.8 * line.size;
    let indents = lines
        .iter()
        .skip(skip)
        .filter(|(_, line)| indented(line))
        .count();
    // Books indent the first line of a paragraph, bibliographies all the others.
    let hanging = indents * 2 > lines.len();
    // Lines that end well before the page does may be a narrow column, or short
    // lines: those start with a capital or a digit each time.
    let capital = |line: &Line| !line.text().starts_with(char::is_lowercase);
    let listed = lines.iter().skip(1).all(|(_, line)| capital(line));
    let bold = |line: &Line| line.runs.iter().all(|run| run.style.bold);
    for i in 1..lines.len() {
        let (before, line) = (&lines[i - 1].1, &lines[i].1);
        let starts = indents > 0 && i > skip && indented(line) != hanging;
        let short = ends_early(before, line, page_right);
        let titled = short && bold(before) && !bold(line);
        lines[i].0 = if before.columns || line.columns {
            Joint::Break
        } else if ends_in_dash(&before.text()) {
            Joint::Wrap
        } else if starts || titled {
            Joint::Paragraph
        } else if ends_early(before, line, right) || listed && short {
            Joint::Break
        } else {
            Joint::Wrap
        };
    }
}

/// Puts a sentence that runs on to the next page or column back together.
fn join_pages(groups: Vec<Group>, norms: &Norms) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for mut group in groups {
        let plain = |group: &Group| !group.heading && !group.mono;
        let runs_on = out.last().is_some_and(|before| {
            let (last, first) = (before.last(), group.first());
            let apart = last.page != first.page || last.y - first.y < -5.0 * first.size;
            let text = last.text();
            let open = !text.trim_end().ends_with(['.', '!', '?', ':', ';']);
            let right = norms.right.get(&last.page).copied().unwrap_or(0.0);
            // A column's lines end left of the page's, but a full one is not short.
            let full = last.x1 > right - 4.0 * last.size || before.lines.len() > 1;
            plain(before)
                && plain(&group)
                && group.marker.is_none()
                && apart
                && open
                && full
                && !last.columns
                && !first.columns
                && same_size(last, first)
                && first.text().starts_with(char::is_lowercase)
        });
        match out.last_mut() {
            Some(before) if runs_on => {
                group.lines[0].0 = Joint::Wrap;
                before.lines.append(&mut group.lines);
            }
            _ => out.push(group),
        }
    }
    out
}

/// Which hyphens at line ends are there only because the word was split.
struct Hyphens {
    /// Words with the hyphens inside them, and the parts between those. Not the
    /// halves at the line ends in question.
    words: HashSet<String>,
    /// Whether a hyphen stays when the document's words do not tell.
    keep: bool,
}

fn bare(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

/// The word around the end of `a` and the start of `b`, in two halves.
fn split_word(a: &str, b: &str) -> Option<(String, String)> {
    let head = a.split_whitespace().next_back()?.strip_suffix(['-', '‐'])?;
    let tail = b.split_whitespace().next()?;
    let letters = head.ends_with(char::is_lowercase) && tail.starts_with(char::is_lowercase);
    letters.then(|| (bare(head), bare(tail)))
}

impl Hyphens {
    /// From the lines of each paragraph and cell.
    fn of<'a>(texts: impl Iterator<Item = Vec<&'a Line>>) -> Hyphens {
        let mut hyphens = Hyphens {
            words: HashSet::new(),
            keep: false,
        };
        let mut halves = Vec::new();
        let mut lines = 0;
        for text in texts {
            let mut after_hyphen = false;
            for (i, line) in text.iter().enumerate() {
                lines += 1;
                let next = text.get(i + 1).map(|next| next.text());
                let text = line.text();
                let split = next.and_then(|next| split_word(&text, &next));
                let mut words: Vec<&str> = text.split_whitespace().collect();
                if split.is_some() {
                    words.pop();
                }
                let whole = words.into_iter().skip(usize::from(after_hyphen));
                for word in whole.map(bare) {
                    hyphens.words.extend(word.split('-').map(str::to_owned));
                    hyphens.words.insert(word);
                }
                after_hyphen = split.is_some();
                halves.extend(split);
            }
        }
        let verdicts = halves.iter().filter_map(|(a, b)| hyphens.stays(a, b));
        let (kept, split): (Vec<bool>, Vec<bool>) = verdicts.partition(|&stays| stays);
        // Hyphenated text splits a word every few lines. Where it is rarer than one
        // in 25, lines only break at the hyphens words have.
        let rare = halves.len() * 25 < lines;
        hyphens.keep = kept.len() > split.len() || kept.len() == split.len() && rare;
        hyphens
    }

    /// What the rest of the document says of a word in two halves, if anything.
    fn stays(&self, head: &str, tail: &str) -> Option<bool> {
        let known = |word: &str| self.words.contains(word);
        match (
            known(&format!("{head}-{tail}")),
            known(&format!("{head}{tail}")),
        ) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            // `one-line` is two words, `infor-mation` none.
            _ => match (known(head.rsplit('-').next().unwrap_or(head)), known(tail)) {
                (true, true) => Some(true),
                (false, false) => Some(false),
                _ => None,
            },
        }
    }

    fn is_split(&self, a: &str, b: &str) -> bool {
        let halves = split_word(a, b);
        halves.is_some_and(|(head, tail)| !self.stays(&head, &tail).unwrap_or(self.keep))
    }
}

enum Piece {
    Text(String, Style, Option<usize>),
    Break,
}

/// Builds the inlines of one paragraph.
struct Paragraph<'a> {
    pieces: Vec<Piece>,
    urls: &'a [String],
}

impl Paragraph<'_> {
    fn push(&mut self, text: &str, style: Style, link: Option<usize>) {
        match self.pieces.last_mut() {
            Some(Piece::Text(last, s, l)) if (*s, *l) == (style, link) => last.push_str(text),
            _ => self.pieces.push(Piece::Text(text.to_owned(), style, link)),
        }
    }

    /// Ends the last line: `split` drops the hyphen of a split word.
    fn wrap(&mut self, split: bool) {
        let Some(Piece::Text(last, ..)) = self.pieces.last_mut() else {
            return;
        };
        if last.ends_with('\u{AD}') || split {
            last.pop();
            return;
        }
        let hyphen = ends_in_dash(last);
        if !hyphen && !last.ends_with(char::is_whitespace) {
            last.push(' ');
        }
    }

    fn finish(self) -> Vec<Inline> {
        let mut out: Vec<Inline> = Vec::new();
        let mut open: Option<usize> = None;
        for piece in unlink_spaces(trim(self.pieces)) {
            let (mut inlines, link) = match piece {
                Piece::Break => (vec![Inline::HardBreak], open),
                Piece::Text(text, style, link) => (styled(&text, style), link),
            };
            match (link, out.last_mut()) {
                (Some(_), Some(Inline::Link { content, .. })) if link == open => {
                    content.append(&mut inlines);
                }
                (Some(url), _) => out.push(Inline::Link {
                    url: self.urls[url].clone(),
                    title: String::new(),
                    content: inlines,
                }),
                (None, _) => out.append(&mut inlines),
            }
            open = link;
        }
        out
    }
}

/// Without breaks and spaces at either end.
fn trim(mut pieces: Vec<Piece>) -> Vec<Piece> {
    let empty = |piece: &Piece| match piece {
        Piece::Text(text, ..) => text.trim().is_empty(),
        Piece::Break => true,
    };
    while pieces.last().is_some_and(empty) {
        pieces.pop();
    }
    let start = pieces.iter().take_while(|piece| empty(piece)).count();
    pieces.drain(..start);
    if let Some(Piece::Text(text, ..)) = pieces.first_mut() {
        *text = text.trim_start().to_owned();
    }
    if let Some(Piece::Text(text, ..)) = pieces.last_mut() {
        text.truncate(text.trim_end().len());
    }
    pieces
}

/// With the spaces at either end of a link after or before it.
fn unlink_spaces(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::with_capacity(pieces.len());
    let link = |piece: Option<&Piece>| match piece {
        Some(Piece::Text(.., link)) => *link,
        _ => None,
    };
    let links: Vec<Option<usize>> = pieces.iter().map(|piece| link(Some(piece))).collect();
    for (i, piece) in pieces.into_iter().enumerate() {
        let Piece::Text(text, style, Some(url)) = piece else {
            out.push(piece);
            continue;
        };
        let starts = i == 0 || links[i - 1] != Some(url);
        let ends = links.get(i + 1) != Some(&Some(url));
        let mut core = text.as_str();
        core = if starts { core.trim_start() } else { core };
        let start = text.len() - core.len();
        core = if ends { core.trim_end() } else { core };
        let parts = [
            (&text[..start], None),
            (core, Some(url)),
            (&text[start + core.len()..], None),
        ];
        let parts = parts.into_iter().filter(|(text, _)| !text.is_empty());
        out.extend(parts.map(|(text, link)| Piece::Text(text.to_owned(), style, link)));
    }
    out
}

/// `text` in its style, the spaces around it left outside.
fn styled(text: &str, style: Style) -> Vec<Inline> {
    let core = text.trim();
    if core.is_empty() || style == Style::default() {
        return vec![Inline::Text(text.to_owned())];
    }
    let start = text.len() - text.trim_start().len();
    let mut inline = if style.mono {
        Inline::Code(core.to_owned())
    } else {
        Inline::Text(core.to_owned())
    };
    if style.italic {
        inline = Inline::Emphasis(vec![inline]);
    }
    if style.bold {
        inline = Inline::Strong(vec![inline]);
    }
    let outside = |text: &str| (!text.is_empty()).then(|| Inline::Text(text.to_owned()));
    [
        outside(&text[..start]),
        Some(inline),
        outside(&text[start + core.len()..]),
    ]
    .into_iter()
    .flatten()
    .collect()
}

struct Builder<'a> {
    urls: &'a [String],
    norms: Norms,
    hyphens: Hyphens,
}

impl Builder<'_> {
    /// The group's paragraphs, without its list marker.
    fn paragraphs(&self, group: &Group) -> Vec<Vec<Inline>> {
        let mut out = Vec::new();
        let new = || Paragraph {
            pieces: Vec::new(),
            urls: self.urls,
        };
        let mut paragraph = new();
        for (i, (joint, line)) in group.lines.iter().enumerate() {
            match joint {
                _ if i == 0 => {}
                Joint::Wrap => {
                    let before = group.lines[i - 1].1.text();
                    paragraph.wrap(self.hyphens.is_split(&before, &line.text()));
                }
                Joint::Break => paragraph.pieces.push(Piece::Break),
                Joint::Paragraph => out.push(std::mem::replace(&mut paragraph, new()).finish()),
            }
            let mut skip = if i == 0 && group.marker.is_some() {
                let text = line.text();
                let word = text.trim_start().find(char::is_whitespace).unwrap_or(0);
                word + text.len() - text.trim_start().len()
            } else {
                0
            };
            for run in &line.runs {
                let cut = skip.min(run.text.len());
                skip -= cut;
                let mut style = run.style;
                style.mono &= !self.norms.body_mono;
                style.bold &= !group.heading;
                if cut < run.text.len() {
                    paragraph.push(&run.text[cut..], style, run.link);
                }
            }
        }
        out.push(paragraph.finish());
        out.retain(|inlines| !inlines.is_empty());
        out
    }

    /// A table: its first row is the header if the file says so, or if it is in bold and
    /// the others are not.
    fn table(&self, table: Table) -> Option<Block> {
        let bold = |row: &[Slot]| {
            let runs = tables::cells(row).flat_map(|(_, line)| &line.runs);
            let mut runs = runs.filter(|run| !run.text.trim().is_empty()).peekable();
            runs.peek().is_some() && runs.all(|run| run.style.bold)
        };
        let header = table.header
            || table
                .rows
                .split_first()
                .is_some_and(|(first, rest)| bold(first) && !rest.iter().all(|row| bold(row)));
        // Where the text of each column ends.
        let mut right: Vec<f64> = Vec::new();
        for (column, line) in table.lines() {
            right.resize(right.len().max(column + 1), f64::MIN);
            right[column] = right[column].max(line.x1);
        }
        let mut out = TableBuilder::default();
        for (n, row) in table.rows.into_iter().enumerate() {
            for (column, slot) in row.into_iter().enumerate() {
                match slot {
                    Slot::Covered => out.covered(),
                    Slot::Below => out.below(),
                    Slot::Cell(lines) if lines.is_empty() => out.cell(Vec::new(), None),
                    Slot::Cell(lines) => {
                        let mut group = Group {
                            lines: lines.into_iter().map(|line| (Joint::Wrap, line)).collect(),
                            marker: None,
                            mono: false,
                            // Its bold is the look of a header.
                            heading: header && n == 0,
                        };
                        set_joints(&mut group, right[column]);
                        let paragraphs = self.paragraphs(&group);
                        out.cell(paragraphs.join(&Inline::HardBreak), None);
                    }
                }
            }
            out.end_row();
        }
        out.end(header).map(Block::Table)
    }

    /// The lines of code, indented as they are placed.
    fn code(&self, group: &Group) -> String {
        let left = group
            .lines
            .iter()
            .map(|(_, line)| line.x0)
            .fold(f64::INFINITY, f64::min);
        let mut out = String::new();
        for (_, line) in &group.lines {
            let text = line.text();
            let width = (line.x1 - line.x0) / text.trim_end().chars().count().max(1) as f64;
            let indent = ((line.x0 - left) / width).round().clamp(0.0, 200.0) as usize;
            out.push_str(&" ".repeat(indent));
            out.push_str(text.trim_end());
            out.push('\n');
        }
        out
    }
}

/// A list still open: its marker's and text's places, its first number, the
/// number its next item has, and its items.
struct List {
    x: f64,
    text_x: f64,
    start: Option<u64>,
    next: Option<u64>,
    items: Vec<Vec<Block>>,
}

#[derive(Default)]
struct Blocks {
    out: Vec<Block>,
    lists: Vec<List>,
}

impl Blocks {
    fn push(&mut self, block: Block) {
        match self.lists.last_mut().and_then(|list| list.items.last_mut()) {
            Some(item) => item.push(block),
            None => self.out.push(block),
        }
    }

    fn close_list(&mut self) {
        if let Some(List { start, items, .. }) = self.lists.pop() {
            let paragraphs = |item: &Vec<Block>| {
                item.iter()
                    .filter(|block| matches!(block, Block::Paragraph(_)))
                    .count()
            };
            let tight = items.iter().all(|item| paragraphs(item) < 2);
            self.push(Block::List {
                start,
                tight,
                items,
            });
        }
    }

    /// Closes the lists whose text `line` is not in line with.
    fn close_to(&mut self, line: &Line) {
        let inside = |list: &List| {
            let shift = (line.x0 - list.text_x) / line.size;
            (-0.5..2.0).contains(&shift) && !line.columns
        };
        while self.lists.last().is_some_and(|list| !inside(list)) {
            self.close_list();
        }
    }

    /// `moved` says that the item starts a new page or column.
    fn item(&mut self, marker: &Marker, size: f64, moved: bool) {
        let near = 0.8 * size;
        // Further than a level is indented: the same level, in another column.
        let shift = self.lists.last().map_or(0.0, |list| marker.x - list.x);
        if moved && shift.abs() > 4.0 * size {
            for list in &mut self.lists {
                list.x += shift;
                list.text_x += shift;
            }
        }
        let next = marker.number.map(|n| n + 1);
        let depth = self.lists.len();
        while let Some(list) = self.lists.last_mut() {
            let level = marker.x - list.x;
            if level >= near && depth < MAX_LISTS {
                break;
            }
            if level > -near && list.next == marker.number {
                list.next = next;
                list.items.push(Vec::new());
                return;
            }
            self.close_list();
        }
        self.lists.push(List {
            x: marker.x,
            text_x: marker.text_x,
            start: marker.number,
            next,
            items: vec![Vec::new()],
        });
    }
}

pub(crate) fn blocks(text: Text, limits: &Limits) -> Result<Vec<Block>> {
    let gutter = if text.has_gaps_for_spaces() {
        tables::WIDE_GUTTER
    } else {
        GUTTER
    };
    let lines = reorder(text.lines);
    let norms = Norms::of(&lines);
    let items = tables::find(
        lines,
        &text.rules,
        &text.tags,
        &tables::Look {
            gutter,
            is_code: &|line| norms.is_code(line),
        },
        limits,
    )?;
    let mut groups: Vec<Group> = Vec::new();
    // Each with the number of the group after it.
    let mut found: Vec<(usize, Table)> = Vec::new();
    let mut lines = Vec::new();
    for item in items {
        match item {
            Item::Line(line) => lines.push(line),
            Item::Table(table) => {
                groups.append(&mut join_pages(
                    group(std::mem::take(&mut lines), &norms),
                    &norms,
                ));
                found.push((groups.len(), table));
            }
        }
    }
    groups.append(&mut join_pages(group(lines, &norms), &norms));
    let mut sizes: Vec<i64> = groups
        .iter()
        .filter(|group| group.heading)
        .map(|group| size_key(group.first().size))
        .collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    // Sizes within half a point are one level.
    sizes.dedup_by(|a, b| *b - *a < 5);
    let paragraphs = groups
        .iter()
        .map(|group| group.lines.iter().map(|(_, line)| line).collect());
    let cells = found
        .iter()
        .flat_map(|(_, table)| table.rows.iter().flatten())
        .filter_map(|slot| match slot {
            Slot::Cell(lines) => Some(lines.iter().collect()),
            Slot::Covered | Slot::Below => None,
        });
    let hyphens = Hyphens::of(paragraphs.chain(cells));
    let mut found = found.into_iter().peekable();
    let builder = Builder {
        urls: &text.urls,
        norms,
        hyphens,
    };
    let mut blocks = Blocks::default();
    let mut code_end: Option<&Line> = None;
    let mut item: Option<&Line> = None;
    for n in 0..=groups.len() {
        while let Some((_, table)) = found.next_if(|(at, _)| *at == n) {
            code_end = None;
            if let Some((_, first)) = table.lines().next() {
                blocks.close_to(first);
            }
            if let Some(table) = builder.table(table) {
                blocks.push(table);
            }
        }
        let Some(group) = groups.get(n) else {
            break;
        };
        let first = group.first();
        if group.mono {
            blocks.close_to(first);
            let code = builder.code(group);
            let gap = code_end.and_then(|last| drop_between(last, first));
            code_end = Some(group.last());
            let list = blocks
                .lists
                .last_mut()
                .and_then(|list| list.items.last_mut());
            let last = list.unwrap_or(&mut blocks.out).last_mut();
            if let (Some(gap), Some(Block::Code { text, .. })) = (gap, last) {
                // Code with a blank line inside.
                let lines = (gap / builder.norms.spacing(first)).round().max(1.0) as usize;
                text.push_str(&"\n".repeat(lines - 1));
                text.push_str(&code);
                continue;
            }
            blocks.push(Block::Code {
                info: String::new(),
                text: code,
            });
            continue;
        }
        code_end = None;
        let mut paragraphs = builder.paragraphs(group);
        let chars: usize = group
            .lines
            .iter()
            .map(|(_, line)| line.text().chars().count())
            .sum();
        if group.heading && chars <= MAX_HEADING_CHARS {
            let size = size_key(first.size);
            let level = sizes.iter().position(|&s| s - size < 5).unwrap_or(0).min(5) as u8 + 1;
            while !blocks.lists.is_empty() {
                blocks.close_list();
            }
            for content in paragraphs {
                blocks.push(Block::Heading { level, content });
            }
            continue;
        }
        match &group.marker {
            Some(marker) => {
                // Below the item before it, unless a new page or column starts between.
                let moved = item.is_some_and(|before| {
                    first.page != before.page || first.y > before.y + before.size
                });
                item = Some(first);
                blocks.item(marker, first.size, moved);
            }
            None => blocks.close_to(first),
        }
        for paragraph in paragraphs.drain(..) {
            blocks.push(Block::Paragraph(paragraph));
        }
    }
    while !blocks.lists.is_empty() {
        blocks.close_list();
    }
    Ok(blocks.out)
}
