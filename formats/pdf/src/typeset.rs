//! Blocks to rows: lines of text that have their place across the page, and
//! their height, but no page yet.

use std::collections::HashMap;
use std::ops::Range;
use std::vec::IntoIter;

use primateria_core::table::{parts, Part};
use primateria_core::{picture, Align, Block, Error, Inline, Result, Table};

use crate::encoding::win_ansi;
use crate::glyphs::{self, GLYPHS};
use crate::helvetica;
use crate::image::Picture;

/// The text's width: A4 with margins of an inch.
pub(crate) const WIDTH: f64 = 451.28;

/// Sizes in points. The decoder takes 1.15 times the usual size for a heading,
/// so the sizes of text, code and tables are closer than that.
const BODY: f64 = 11.0;
const SMALL: f64 = 10.0;
const HEADINGS: [f64; 6] = [22.0, 19.0, 17.0, 15.5, 14.0, 13.0];
/// A wide table's text shrinks down to this.
const SMALLEST: f64 = 4.0;
/// From one line to the next, and from a line's top to its foot, in sizes.
const LEADING: f64 = 1.3;
const FOOT: f64 = 0.95;
/// Between paragraphs, and between the items of a tight list.
const GAP: f64 = 8.0;
const TIGHT: f64 = 2.0;
/// Around code.
const INSET: f64 = 6.0;
/// Quotes and lists move in no further than leaves this much.
const NARROWEST: f64 = 120.0;
/// A pixel of a picture, 96 to the inch, and the most height one gets, which leaves
/// room for what is around it on a page.
pub(crate) const PIXEL: f64 = 0.75;
const TALLEST: f64 = 640.0;
/// Wider tables show no lines between their columns, which would be a point or two
/// apart, and as many for each line of text.
const RULED: usize = 50;

const NEW_LINE: u16 = b'\n' as u16;
const SPACE: u16 = b' ' as u16;
const HYPHEN: u16 = b'-' as u16;

/// How text looks. `link` counts in `Typesetter::links`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Style {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) mono: bool,
    pub(crate) link: Option<u32>,
    /// Not text but the picture of this number in `Typesetter::pictures`, with its
    /// width and height in sizes.
    pub(crate) picture: Option<(u32, f32, f32)>,
}

/// Codes from here on are places in `GLYPHS`. Those below are Windows-1252.
pub(crate) const OWN: u16 = 256;

/// A character, or `\n` for a line that ends here.
#[derive(Clone, Copy)]
struct Char {
    code: u16,
    style: Style,
}

impl Char {
    /// In sizes.
    fn width(self) -> f64 {
        if let Some((_, width, _)) = self.style.picture {
            return width.into();
        }
        let thousandths = match u8::try_from(self.code) {
            // shortcut: in code, letters from here are as wide as in text, so what follows
            // them is not in its column; a fixed-width font of them would be another 60 KB.
            Err(_) => GLYPHS[usize::from(self.code - OWN)].width,
            Ok(_) if self.style.mono => 600,
            Ok(code) => helvetica::width(code, self.style.bold),
        };
        f64::from(thousandths) / 1000.0
    }
}

fn width(chars: &[Char]) -> f64 {
    chars.iter().map(|c| c.width()).sum()
}

/// Text in one style, or a picture. Places are from the left margin and from the row's top.
pub(crate) struct Run {
    /// Its place in reading order: the lines of a table's cells take turns in
    /// the rows, and are read cell by cell.
    pub(crate) order: usize,
    pub(crate) x: f64,
    pub(crate) foot: f64,
    pub(crate) width: f64,
    pub(crate) size: f64,
    pub(crate) style: Style,
    /// Codes that are all below `OWN`, or all not.
    pub(crate) text: Vec<u16>,
}

/// A filled rectangle; `gray` is 0 for black.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fill {
    pub(crate) x: f64,
    pub(crate) width: f64,
    pub(crate) top: f64,
    pub(crate) height: f64,
    pub(crate) gray: f64,
}

#[derive(Default)]
pub(crate) struct Row {
    pub(crate) height: f64,
    /// Space between blocks, which no page starts with.
    pub(crate) gap: bool,
    /// Stays on one page with the next row.
    pub(crate) keep: bool,
    pub(crate) fills: Vec<Fill>,
    pub(crate) runs: Vec<Run>,
}

/// The part of the width a block has, and the places of the bars of the quotes
/// it is in.
#[derive(Clone)]
struct Frame {
    left: f64,
    right: f64,
    bars: Vec<f64>,
}

impl Frame {
    fn width(&self) -> f64 {
        self.right - self.left
    }

    fn indented(&self, by: f64) -> Frame {
        let left = (self.left + by).min(self.right - NARROWEST);
        Frame {
            left: left.max(self.left),
            ..self.clone()
        }
    }
}

/// The text of a table's cell, and the lines of it that no row has yet.
struct CellText {
    order: usize,
    chars: Vec<Char>,
    lines: IntoIter<Range<usize>>,
}

#[derive(Default)]
pub(crate) struct Typesetter {
    pub(crate) rows: Vec<Row>,
    /// The addresses of links.
    pub(crate) links: Vec<String>,
    pub(crate) pictures: Vec<Picture>,
    /// The number of the picture at an address, or `None` when it cannot be shown.
    by_url: HashMap<String, Option<u32>>,
    order: usize,
}

impl Typesetter {
    pub(crate) fn document(&mut self, blocks: &[Block]) -> Result<()> {
        let page = Frame {
            left: 0.0,
            right: WIDTH,
            bars: Vec::new(),
        };
        self.blocks(blocks, &page, false)
    }

    fn blocks(&mut self, blocks: &[Block], frame: &Frame, tight: bool) -> Result<()> {
        let heading = |block: &Block| matches!(block, Block::Heading { .. });
        for (i, block) in blocks.iter().enumerate() {
            if let Some(before) = i.checked_sub(1).map(|i| &blocks[i]) {
                let height = match (heading(before), heading(block)) {
                    (_, true) => 14.0,
                    (true, false) => 5.0,
                    _ if tight => TIGHT,
                    _ => GAP,
                };
                self.gap(frame, height).keep = heading(before);
            }
            self.block(block, frame)?;
        }
        Ok(())
    }

    fn block(&mut self, block: &Block, frame: &Frame) -> Result<()> {
        match block {
            Block::Paragraph(content) => {
                let chars = self.chars(content, Style::default(), BODY, frame.width())?;
                self.lines(&chars, BODY, frame);
            }
            Block::Heading { level, content } => {
                let bold = Style {
                    bold: true,
                    ..Style::default()
                };
                let size = HEADINGS[usize::from(level.clamp(&1, &6) - 1)];
                let chars = self.chars(content, bold, size, frame.width())?;
                let first = self.rows.len();
                self.lines(&chars, size, frame);
                for row in &mut self.rows[first..] {
                    row.keep = true;
                }
            }
            Block::ThematicBreak => {
                let line = Fill {
                    x: frame.left,
                    width: frame.right - frame.left,
                    top: 4.0,
                    height: 0.5,
                    gray: 0.6,
                };
                self.row(frame, 8.5).fills.push(line);
            }
            Block::Quote(blocks) => {
                let mut inner = frame.indented(14.0);
                if inner.left > frame.left {
                    inner.bars.push(frame.left);
                }
                self.blocks(blocks, &inner, false)?;
            }
            Block::List {
                start,
                tight,
                items,
            } => self.list(*start, *tight, items, frame)?,
            Block::Code { text, .. } => self.code(text, frame)?,
            Block::Table(table) => self.table(table, frame)?,
            _ => return Err(Error::UnsupportedFeature("pdf: unknown block")),
        }
        Ok(())
    }

    fn list(
        &mut self,
        start: Option<u64>,
        tight: bool,
        items: &[Vec<Block>],
        frame: &Frame,
    ) -> Result<()> {
        let marker = |i: usize| -> Vec<Char> {
            let text = match start {
                Some(start) => format!("{}.", start.saturating_add(i as u64)).into_bytes(),
                // A bullet.
                None => vec![0x95],
            };
            let style = Style::default();
            let code = |&code: &u8| Char {
                code: code.into(),
                style,
            };
            text.iter().map(code).collect()
        };
        let widest = width(&marker(items.len().saturating_sub(1))) * BODY;
        let inner = frame.indented((widest + 6.0).max(18.0));
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                self.gap(frame, if tight { TIGHT } else { GAP });
            }
            let first = self.rows.len();
            let order = self.next_order();
            self.blocks(item, &inner, tight)?;
            if self.rows.len() == first {
                self.row(frame, BODY * LEADING);
            }
            // Beside the item's first text.
            let with_text = self.rows[first..].iter().position(|r| !r.runs.is_empty());
            let row = &mut self.rows[first + with_text.unwrap_or(0)];
            let foot = row.runs.first().map_or(BODY * FOOT, |run| run.foot);
            put(row, &marker(i), order, frame.left, foot, BODY);
        }
        Ok(())
    }

    fn code(&mut self, text: &str, frame: &Frame) -> Result<()> {
        let style = Style {
            mono: true,
            ..Style::default()
        };
        let space = (frame.right - frame.left - 2.0 * INSET) / SMALL;
        self.shaded(frame, INSET);
        for line in text.lines() {
            let mut chars = Vec::new();
            for c in line.chars() {
                let count = if c == '\t' { 4 - chars.len() % 4 } else { 1 };
                let c = if c == '\t' { ' ' } else { c };
                if let Some(code) = code(c)? {
                    chars.resize(chars.len() + count, Char { code, style });
                }
            }
            for line in wrap(&chars, space) {
                let order = self.next_order();
                let row = self.shaded(frame, SMALL * LEADING);
                let x = frame.left + INSET;
                put(row, &chars[line], order, x, SMALL * FOOT, SMALL);
            }
        }
        self.shaded(frame, INSET);
        Ok(())
    }

    /// The text is smaller where the columns' longest words do not fit otherwise. That
    /// of a cell merged with others goes on in the lines of the rows below.
    fn table(&mut self, table: &Table, frame: &Frame) -> Result<()> {
        let columns = table.columns();
        if columns == 0 {
            return Ok(());
        }
        let parts = parts(&table.grid());
        let rows = || {
            let rows = table.rows.iter().zip(&parts);
            rows.filter(|(row, _)| !row.is_empty()).enumerate()
        };
        let style = |row: usize| Style {
            bold: table.header && row == 0,
            ..Style::default()
        };
        let space = frame.width();
        let pad = (space / columns as f64 / 8.0).min(4.0);
        let room = space - 2.0 * pad * columns as f64;
        // What is between the text of the columns that a cell is over.
        let between = |part: &Part| 2.0 * pad * (part.columns - 1) as f64;
        let share_of_room =
            |part: &Part| room / columns as f64 * part.columns as f64 + between(part);
        // The cells' text is made twice rather than held for the whole table.
        let links = self.links.len();
        let (mut words, mut lines) = (vec![0.0f64; columns], vec![0.0f64; columns]);
        let mut merged = Vec::new();
        for (at, (row, parts)) in rows() {
            for part in parts.iter().filter(|part| part.first) {
                let chars = self.chars(&row[part.column], style(at), SMALL, share_of_room(part))?;
                let (mut longest_word, mut longest) = (0.0f64, 0.0f64);
                for line in chars.split(|c| c.code == NEW_LINE) {
                    longest = longest.max(width(line));
                    for word in line.split(|c| c.code == SPACE) {
                        longest_word = longest_word.max(width(word));
                    }
                }
                if part.columns > 1 {
                    merged.push((part, longest_word, longest));
                    continue;
                }
                words[part.column] = words[part.column].max(longest_word);
                lines[part.column] = lines[part.column].max(longest);
            }
        }
        self.links.truncate(links);
        // What the columns of a merged cell lack for its text, each has a part of.
        merged.sort_by_key(|(part, ..)| part.columns);
        for (part, word, line) in merged {
            for (widths, needed) in [(&mut words, word), (&mut lines, line)] {
                let widths = &mut widths[part.column..part.column + part.columns];
                let lacks = needed - between(part) / SMALL - widths.iter().sum::<f64>();
                for width in widths {
                    *width += lacks.max(0.0) / part.columns as f64;
                }
            }
        }

        let least: f64 = words.iter().sum();
        let size = if least * SMALL > room {
            (room / least).max(SMALLEST)
        } else {
            SMALL
        };
        let mut edges = vec![frame.left];
        for width in share(&words, &lines, room / size) {
            edges.push(edges[edges.len() - 1] + width * size + 2.0 * pad);
        }
        let room = |part: &Part| edges[part.column + part.columns] - edges[part.column] - 2.0 * pad;

        // The cells that go on in the next row, by column.
        let mut held: HashMap<usize, CellText> = HashMap::new();
        for (at, (row, parts)) in rows() {
            let mut cells = Vec::with_capacity(parts.len());
            for part in parts {
                let order = self.next_order();
                let text = if part.first {
                    let content = &row[part.column];
                    let chars = self.chars(content, style(at), SMALL, share_of_room(part))?;
                    let lines = wrap(&chars, room(part) / size).into_iter();
                    Some(CellText {
                        order,
                        chars,
                        lines,
                    })
                } else {
                    held.remove(&part.column)
                };
                cells.extend(text.map(|text| (part, text)));
            }
            let ends = cells.iter().filter(|(part, _)| part.last);
            let height = ends.map(|(_, text)| text.lines.len()).max();
            let height = height.unwrap_or(1).max(1);
            let inner = if columns > RULED { 1 } else { columns };
            let within = |x: &usize| {
                let over = |part: &Part| part.column < *x && *x < part.column + part.columns;
                parts.iter().any(over)
            };
            let bars: Vec<usize> = (0..inner).filter(|x| !within(x)).chain([columns]).collect();
            let mut open: Vec<usize> = (0..cells.len()).collect();
            for line in 0..height {
                let (first, last) = (line == 0, line + 1 == height);
                let above = if first { 3.0 } else { 0.0 };
                let below = if last { 3.0 } else { 0.0 };
                let mut foot = size * FOOT;
                for &cell in &open {
                    let CellText { chars, lines, .. } = &cells[cell].1;
                    if let Some(line) = lines.as_slice().first() {
                        foot = foot.max(Self::foot(&chars[line.clone()], size));
                    }
                }
                let foot = above + foot;
                let height = foot + size * (LEADING - FOOT) + below;
                let out = self.row(frame, height);
                out.keep = !last || table.header && at == 0;
                let line_at = |x: f64, top: f64, width: f64, height: f64| Fill {
                    x,
                    width,
                    top,
                    height,
                    gray: 0.6,
                };
                for &bar in &bars {
                    out.fills.push(line_at(edges[bar], 0.0, 0.5, out.height));
                }
                // Not through a cell that is in both rows.
                let mut across = |top: f64, goes_on: fn(&Part) -> bool| {
                    let mut from = 0;
                    let end = Part {
                        column: columns,
                        columns: 0,
                        first: false,
                        last: false,
                    };
                    for part in parts.iter().filter(|part| goes_on(part)).chain([&end]) {
                        if part.column > from {
                            let width = edges[part.column] - edges[from] + 0.5;
                            out.fills.push(line_at(edges[from], top, width, 0.5));
                        }
                        from = part.column + part.columns;
                    }
                };
                if first {
                    across(0.0, |part| !part.first);
                }
                if last {
                    across(height, |part| !part.last);
                }
                open.retain(|&cell| {
                    let (part, text) = &mut cells[cell];
                    let Some(line) = text.lines.next() else {
                        return false;
                    };
                    let line = &text.chars[line];
                    let free = || (room(part) - width(line) * size).max(0.0);
                    let indent = match table.align.get(part.column).copied().flatten() {
                        Some(Align::Center) => free() / 2.0,
                        Some(Align::Right) => free(),
                        _ => 0.0,
                    };
                    let x = edges[part.column] + pad + indent;
                    put(out, line, text.order, x, foot, size);
                    true
                });
            }
            let go_on = cells.into_iter().filter(|(part, _)| !part.last);
            held.extend(go_on.map(|(part, text)| (part.column, text)));
        }
        Ok(())
    }

    fn lines(&mut self, chars: &[Char], size: f64, frame: &Frame) {
        for line in wrap(chars, frame.width() / size) {
            let order = self.next_order();
            let foot = Self::foot(&chars[line.clone()], size);
            let row = self.row(frame, foot + size * (LEADING - FOOT));
            put(row, &chars[line], order, frame.left, foot, size);
        }
    }

    /// From a line's top to its foot, where its pictures stand.
    fn foot(line: &[Char], size: f64) -> f64 {
        let pictures = line.iter().filter_map(|c| c.style.picture);
        let heights = pictures.map(|(.., height)| f64::from(height) * size);
        heights.fold(size * FOOT, f64::max)
    }

    fn next_order(&mut self) -> usize {
        self.order += 1;
        self.order
    }

    /// A new row with the bars of the quotes around it.
    fn row(&mut self, frame: &Frame, height: f64) -> &mut Row {
        let bar = |&x: &f64| Fill {
            x,
            width: 2.0,
            top: 0.0,
            height,
            gray: 0.8,
        };
        self.rows.push(Row {
            height,
            fills: frame.bars.iter().map(bar).collect(),
            ..Row::default()
        });
        let last = self.rows.len() - 1;
        &mut self.rows[last]
    }

    fn gap(&mut self, frame: &Frame, height: f64) -> &mut Row {
        let row = self.row(frame, height);
        row.gap = true;
        row
    }

    fn shaded(&mut self, frame: &Frame, height: f64) -> &mut Row {
        let shade = Fill {
            x: frame.left,
            width: frame.right - frame.left,
            top: 0.0,
            height,
            gray: 0.95,
        };
        let row = self.row(frame, height);
        row.fills.push(shade);
        row
    }

    /// The characters of text of `size`, with pictures at most `room` wide.
    fn chars(
        &mut self,
        content: &[Inline],
        style: Style,
        size: f64,
        room: f64,
    ) -> Result<Vec<Char>> {
        let mut out = Vec::new();
        self.inlines(content, style, &mut out)?;
        for (_, width, height) in out.iter_mut().filter_map(|c| c.style.picture.as_mut()) {
            let pixels = (*width as u32, *height as u32);
            let points = picture::fit(pixels, PIXEL, (room, TALLEST));
            (*width, *height) = ((points.0 / size) as f32, (points.1 / size) as f32);
        }
        Ok(out)
    }

    /// The number of the picture that `url` holds.
    fn picture(&mut self, url: &str) -> Option<u32> {
        if let Some(number) = self.by_url.get(url) {
            return *number;
        }
        let picture = picture::from_url(url).and_then(|bytes| Picture::read(&bytes));
        let number = picture.map(|picture| {
            self.pictures.push(picture);
            self.pictures.len() as u32 - 1
        });
        self.by_url.insert(url.to_owned(), number);
        number
    }

    fn inlines(&mut self, content: &[Inline], style: Style, out: &mut Vec<Char>) -> Result<()> {
        for inline in content {
            match inline {
                Inline::Text(text) => push(text, style, out)?,
                Inline::Code(text) => {
                    let style = Style {
                        mono: true,
                        ..style
                    };
                    push(text, style, out)?;
                }
                Inline::Emphasis(inner) => {
                    let style = Style {
                        italic: true,
                        ..style
                    };
                    self.inlines(inner, style, out)?;
                }
                Inline::Strong(inner) => {
                    let style = Style {
                        bold: true,
                        ..style
                    };
                    self.inlines(inner, style, out)?;
                }
                Inline::SoftBreak => push(" ", style, out)?,
                Inline::HardBreak => push("\n", style, out)?,
                Inline::Link { url, content, .. } => self.link(url, content, style, out)?,
                Inline::Image {
                    url,
                    alt,
                    width,
                    height,
                    ..
                } if url.starts_with("data:") => {
                    match self.picture(url) {
                        Some(number) => {
                            let own = self.pictures[number as usize].size();
                            // In pixels until `chars` knows the room.
                            let (width, height) = picture::shown(own, *width, *height);
                            let picture = Some((number, width as f32, height as f32));
                            let style = Style { picture, ..style };
                            out.push(Char { code: 0, style });
                        }
                        None => self.inlines(alt, style, out)?,
                    }
                }
                Inline::Image { url, alt, .. } if alt.is_empty() => {
                    self.link(url, &[Inline::Text(url.clone())], style, out)?;
                }
                Inline::Image { url, alt, .. } => self.link(url, alt, style, out)?,
                _ => return Err(Error::UnsupportedFeature("pdf: unknown inline")),
            }
        }
        Ok(())
    }

    fn link(
        &mut self,
        url: &str,
        content: &[Inline],
        style: Style,
        out: &mut Vec<Char>,
    ) -> Result<()> {
        // A link inside a link (HTML allows none) stays text.
        let link = style.link.unwrap_or(self.links.len() as u32);
        if style.link.is_none() {
            self.links.push(url.to_owned());
        }
        let link = Some(link);
        self.inlines(content, Style { link, ..style }, out)
    }
}

/// The widths of columns whose longest word and line are these. What is short stays
/// on one line, and the others have the same width, or their longest word's.
fn share(words: &[f64], lines: &[f64], room: f64) -> Vec<f64> {
    let least: f64 = words.iter().sum();
    if least > room {
        return words.iter().map(|word| word * room / least).collect();
    }
    let within = |most: f64| -> Vec<f64> {
        let both = words.iter().zip(lines);
        both.map(|(word, line)| line.min(most).max(*word)).collect()
    };
    let (mut fits, mut over) = (0.0, room);
    // Each time half as far off.
    for _ in 0..30 {
        let middle = (fits + over) / 2.0;
        if within(middle).iter().sum::<f64>() <= room {
            fits = middle;
        } else {
            over = middle;
        }
    }
    within(fits)
}

/// `None` for a soft hyphen: it only says where a word may be split, which this
/// typesetter does not do.
fn code(c: char) -> Result<Option<u16>> {
    if c == '\u{AD}' {
        return Ok(None);
    }
    // shortcut: no East Asian scripts, whose fonts are megabytes, and none whose letters
    // join or run from right to left; those need a font from the caller, and shaping.
    let missing = Error::WouldLoseData("pdf: character without a glyph");
    let own = || glyphs::place(c).map(|place| OWN + place);
    win_ansi(c)
        .map(u16::from)
        .or_else(own)
        .map(Some)
        .ok_or(missing)
}

fn push(text: &str, style: Style, out: &mut Vec<Char>) -> Result<()> {
    for c in text.chars() {
        let code = match c {
            '\n' => Some(NEW_LINE),
            '\r' | '\t' => Some(SPACE),
            c => code(c)?,
        };
        out.extend(code.map(|code| Char { code, style }));
    }
    Ok(())
}

/// Adds text to a row, a run for each style and picture.
fn put(row: &mut Row, chars: &[Char], order: usize, mut x: f64, foot: f64, size: f64) {
    let alike = |a: &Char, b: &Char| a.style == b.style && (a.code < OWN) == (b.code < OWN);
    for part in chars.chunk_by(|a, b| alike(a, b) && a.style.picture.is_none()) {
        let width = width(part) * size;
        row.runs.push(Run {
            order,
            x,
            foot,
            width,
            size,
            style: part[0].style,
            text: part.iter().map(|c| c.code).collect(),
        });
        x += width;
    }
}

/// The lines of `chars`, at least one, each at most `space` wide without the
/// spaces that end it. A word is split only when it is wider than a line.
fn wrap(chars: &[Char], space: f64) -> Vec<Range<usize>> {
    // Sums of the same widths in another order differ in the last digits.
    let space = space + 1e-6;
    let mut lines = Vec::new();
    let mut end_line = |start: usize, end: usize| {
        let spaces = chars[start..end].iter().rev();
        lines.push(start..end - spaces.take_while(|c| c.code == SPACE).count());
    };
    let (mut start, mut at, mut x) = (0, 0, 0.0);
    // The last space after a word.
    let mut gap = None;
    let mut in_word = false;
    while let Some(c) = chars.get(at) {
        if c.code == NEW_LINE {
            end_line(start, at);
            (start, x, gap, in_word) = (at + 1, 0.0, None, false);
        } else if c.code == SPACE {
            gap = if in_word { Some(at) } else { gap };
            x += c.width();
        } else if x + c.width() > space && at > start {
            // Not after a hyphen, which readers take for one that splits the word.
            let hyphens = chars[start..at]
                .iter()
                .rev()
                .take_while(|c| c.code == HYPHEN);
            let split = at - hyphens.count();
            let end = gap.unwrap_or(if split > start { split } else { at });
            end_line(start, end);
            let spaces = chars[end..].iter().take_while(|c| c.code == SPACE);
            start = end + spaces.count();
            (at, x, gap, in_word) = (start, 0.0, None, false);
            continue;
        } else {
            x += c.width();
            in_word = true;
        }
        at += 1;
    }
    end_line(start, chars.len());
    lines
}
