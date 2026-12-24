//! Blocks to rows: lines of text that have their place across the page, and
//! their height, but no page yet.

use std::collections::HashMap;
use std::ops::Range;

use primateria_core::{picture, Block, Error, Inline, Result, Table};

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
    /// width in sizes.
    pub(crate) picture: Option<(u32, f32)>,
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
        if let Some((_, width)) = self.style.picture {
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
            Block::Table(Table { header, rows, .. }) => self.table(*header, rows, frame)?,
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

    /// The text is smaller where the columns' longest words do not fit otherwise.
    fn table(&mut self, header: bool, rows: &[Vec<Vec<Inline>>], frame: &Frame) -> Result<()> {
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return Ok(());
        }
        let rows = || rows.iter().filter(|row| !row.is_empty()).enumerate();
        let style = |row: usize| Style {
            bold: header && row == 0,
            ..Style::default()
        };
        let space = frame.width();
        let pad = (space / columns as f64 / 8.0).min(4.0);
        let room = space - 2.0 * pad * columns as f64;
        let share_of_room = room / columns as f64;
        // The cells' text is made twice rather than held for the whole table.
        let links = self.links.len();
        let (mut words, mut lines) = (vec![0.0f64; columns], vec![0.0f64; columns]);
        for (at, row) in rows() {
            for (column, cell) in row.iter().enumerate() {
                let chars = self.chars(cell, style(at), SMALL, share_of_room)?;
                for line in chars.split(|c| c.code == NEW_LINE) {
                    lines[column] = lines[column].max(width(line));
                    for word in line.split(|c| c.code == SPACE) {
                        words[column] = words[column].max(width(word));
                    }
                }
            }
        }
        self.links.truncate(links);

        let least: f64 = words.iter().sum();
        let size = if least * SMALL > room {
            (room / least).max(SMALLEST)
        } else {
            SMALL
        };
        let widths = share(&words, &lines, room / size);
        let mut edges = vec![frame.left];
        for width in &widths {
            edges.push(edges[edges.len() - 1] + width * size + 2.0 * pad);
        }

        for (at, row) in rows() {
            let mut cells = Vec::with_capacity(row.len());
            for (cell, &width) in row.iter().zip(&widths) {
                let chars = self.chars(cell, style(at), SMALL, share_of_room)?;
                let lines = wrap(&chars, width);
                cells.push((chars, lines));
            }
            let height = cells.iter().map(|(_, lines)| lines.len()).max();
            let height = height.unwrap_or(1);
            let order = self.order + 1;
            self.order += cells.len();
            let inner = if columns > RULED { 1 } else { columns };
            let mut open: Vec<usize> = (0..cells.len()).collect();
            for line in 0..height {
                let (first, last) = (line == 0, line + 1 == height);
                let above = if first { 3.0 } else { 0.0 };
                let below = if last { 3.0 } else { 0.0 };
                let mut foot = size * FOOT;
                for &column in &open {
                    let (chars, lines) = &cells[column];
                    if let Some(line) = lines.get(line) {
                        foot = foot.max(self.foot(&chars[line.clone()], size));
                    }
                }
                let foot = above + foot;
                let height = foot + size * (LEADING - FOOT) + below;
                let out = self.row(frame, height);
                out.keep = !last || header && at == 0;
                let line_at = |x: f64, top: f64, width: f64, height: f64| Fill {
                    x,
                    width,
                    top,
                    height,
                    gray: 0.6,
                };
                for x in edges[..inner].iter().chain(edges.last()) {
                    out.fills.push(line_at(*x, 0.0, 0.5, out.height));
                }
                let across = edges[columns] - edges[0] + 0.5;
                if first {
                    out.fills.push(line_at(edges[0], 0.0, across, 0.5));
                }
                if last {
                    out.fills.push(line_at(edges[0], out.height, across, 0.5));
                }
                open.retain(|&column| {
                    let (chars, lines) = &cells[column];
                    let Some(line) = lines.get(line) else {
                        return false;
                    };
                    let x = edges[column] + pad;
                    put(out, &chars[line.clone()], order + column, x, foot, size);
                    true
                });
            }
        }
        Ok(())
    }

    fn lines(&mut self, chars: &[Char], size: f64, frame: &Frame) {
        for line in wrap(chars, frame.width() / size) {
            let order = self.next_order();
            let foot = self.foot(&chars[line.clone()], size);
            let row = self.row(frame, foot + size * (LEADING - FOOT));
            put(row, &chars[line], order, frame.left, foot, size);
        }
    }

    /// From a line's top to its foot, where its pictures stand.
    fn foot(&self, line: &[Char], size: f64) -> f64 {
        let pictures = line.iter().filter_map(|c| c.style.picture);
        let heights = pictures.map(|(number, width)| {
            let (across, down) = self.pictures[number as usize].size();
            f64::from(width) * size * f64::from(down) / f64::from(across)
        });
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
        for picture in out.iter_mut().filter_map(|c| c.style.picture.as_mut()) {
            let pixels = self.pictures[picture.0 as usize].size();
            let (width, _) = picture::fit(pixels, PIXEL, (room, TALLEST));
            picture.1 = (width / size) as f32;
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
                Inline::Image { url, alt, .. } if url.starts_with("data:") => {
                    match self.picture(url) {
                        Some(number) => {
                            let picture = Some((number, 0.0));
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
