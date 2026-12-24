//! DOC documents (MS-DOC, the binary format of Word 97 to 2003) into the
//! document IR.

use std::collections::HashMap;

use primateria_core::{
    text::decode_windows_1252, DecodeContext, Decoder, Document, Error, Limits, Object, Result,
};

use crate::cfb::{u16_at, u32_at, Compound};
use crate::docx::{drop_look, is_code_style, Builder, Cell, Kind, Link, Piece, MONOSPACE};
use crate::edges::{Cover, Layout, Rows};
use crate::numbering::{Level, Numbering};
use crate::rtf::hyperlink;

/// Decodes the main text, as the DOCX decoder does: headings by style (also a
/// localized one) or outline level, quotes and code by style, lists, tables with
/// their merged cells, bold, italic, code (a monospace font), links, line breaks
/// and tabs; an empty paragraph with a line below it is a thematic break. Left out:
/// hidden and deleted text, headers, footers, footnotes, comments, pictures and
/// text boxes, and formatting that a "fast save" added after the text.
///
/// Errors: `Corrupt("cfb: ...")`/`Corrupt("doc: ...")` for a damaged file;
/// `UnsupportedFeature` for an encrypted document, and for one of Word 95 or
/// older; `LimitExceeded("data nodes")` for more covered table cells than the data
/// node limit.
#[derive(Debug, Default, Clone, Copy)]
pub struct DocDecoder;

const TRUNCATED: Error = Error::Corrupt("doc: truncated file");

impl Decoder for DocDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let file = Compound::open(input)?;
        let main = file
            .read("WordDocument")?
            .ok_or(Error::Corrupt("doc: no document"))?;
        const WORD_97: u16 = 0x00C1;
        if u16_at(&main, 2).ok_or(TRUNCATED)? < WORD_97 {
            return Err(Error::UnsupportedFeature("doc: older than Word 97"));
        }
        let flags = u16_at(&main, 10).ok_or(TRUNCATED)?;
        if flags & 0x0100 != 0 {
            return Err(Error::UnsupportedFeature("doc: encrypted document"));
        }
        let name = if flags & 0x0200 != 0 {
            "1Table"
        } else {
            "0Table"
        };
        let tables = file
            .read(name)?
            .ok_or(Error::Corrupt("doc: no table stream"))?;
        let blocks = Reader::new(&main, &tables, limits)?
            .read()?
            .finish(limits)?;
        Ok(Object::Document(Document { blocks }))
    }
}

/// The index of each table's place in the header.
const STYLES: usize = 1;
const CHARACTERS: usize = 12;
const PARAGRAPHS: usize = 13;
const FONTS: usize = 15;
const PIECES: usize = 33;
const LISTS: usize = 73;
const USES: usize = 74;

/// A stretch of the text's bytes, and the property changes for it.
struct Run<'a> {
    start: u32,
    end: u32,
    /// The paragraph style, for paragraphs.
    style: u16,
    changes: &'a [u8],
}

/// Runs by where they start, and the one last found.
struct Runs<'a> {
    runs: Vec<Run<'a>>,
    last: usize,
}

impl<'a> Runs<'a> {
    /// Reads the pages of 512 bytes that `table` lists.
    fn new(main: &'a [u8], table: &[u8], of_paragraphs: bool) -> Result<Self> {
        const PAGE: usize = 512;
        let mut runs = Vec::new();
        let pages = table.len().saturating_sub(4) / 8;
        for page in 0..pages {
            let number = u32_at(table, 4 * (pages + 1 + page)).ok_or(TRUNCATED)? & 0x3F_FFFF;
            let at = number as usize * PAGE;
            let page = main.get(at..at + PAGE).ok_or(TRUNCATED)?;
            let count = usize::from(page[PAGE - 1]);
            // Each run has the word its changes are at, a paragraph's among
            // other bytes.
            let size = if of_paragraphs { 13 } else { 1 };
            if 4 * (count + 1) + size * count >= PAGE {
                return Err(Error::Corrupt("doc: bad page of properties"));
            }
            for run in 0..count {
                let edge = |at: usize| u32_at(page, 4 * at).expect("checked above");
                let word = usize::from(page[4 * (count + 1) + size * run]);
                let rest = if word == 0 {
                    &[]
                } else {
                    &page[2 * word..PAGE - 1]
                };
                let changes = if of_paragraphs {
                    // The length in words, less a byte; or 0, then in words.
                    match rest {
                        [0] => None,
                        [0, len, rest @ ..] => rest.get(..2 * usize::from(*len)),
                        [len, rest @ ..] => rest.get(..2 * usize::from(*len) - 1),
                        [] => Some(&[][..]),
                    }
                } else {
                    match rest {
                        [len, rest @ ..] => rest.get(..usize::from(*len)),
                        [] => Some(&[][..]),
                    }
                };
                let mut changes = changes.ok_or(TRUNCATED)?;
                let mut style = 0;
                if of_paragraphs {
                    style = u16_at(changes, 0).unwrap_or(0);
                    changes = changes.get(2..).unwrap_or(&[]);
                }
                runs.push(Run {
                    start: edge(run),
                    end: edge(run + 1),
                    style,
                    changes,
                });
            }
        }
        runs.sort_by_key(|run| run.start);
        Ok(Self { runs, last: 0 })
    }

    /// The run that the byte at `at` is in, and whether it is another one than
    /// last time.
    fn find(&mut self, at: u32) -> (Option<&Run<'a>>, bool) {
        let holds = |run: &Run| run.start <= at && at < run.end;
        let changed = !self.runs.get(self.last).is_some_and(holds);
        if changed {
            let after = self.runs.partition_point(|run| run.start <= at);
            self.last = after.wrapping_sub(1);
        }
        (self.runs.get(self.last).filter(|run| holds(run)), changed)
    }
}

/// The property changes of a run: their codes and operands.
fn changes(mut bytes: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        let code = u16_at(bytes, 0)?;
        let rest = &bytes[2..];
        const TABLE: u16 = 0xD608;
        const TABS: u16 = 0xC615;
        let (skip, len) = match code >> 13 {
            0 | 1 => (0, 1),
            2 | 4 | 5 => (0, 2),
            3 => (0, 4),
            7 => (0, 3),
            _ if code == TABLE => (2, usize::from(u16_at(rest, 0)?).checked_sub(1)?),
            _ if code == TABS && rest.first() == Some(&255) => {
                let deleted = 4 * usize::from(*rest.get(1)?);
                let added = 3 * usize::from(*rest.get(2 + deleted)?);
                (1, 2 + deleted + added)
            }
            _ => (1, usize::from(*rest.first()?)),
        };
        let operand = rest.get(skip..skip + len)?;
        bytes = &rest[skip + len..];
        Some((code, operand))
    })
}

/// The paragraph being ended.
#[derive(Default)]
struct Paragraph {
    style: u16,
    outline: Option<u8>,
    list: u16,
    level: u8,
    rule: bool,
    in_table: bool,
    /// The mark that ends a row, and how that is laid out.
    ends_row: bool,
    layout: Layout,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Format {
    bold: bool,
    italic: bool,
    code: bool,
    /// Hidden or deleted.
    hidden: bool,
    /// The character stands for something else.
    special: bool,
    /// It stands for this one.
    symbol: Option<char>,
}

struct Reader<'a> {
    main: &'a [u8],
    /// The pieces the text is in: how many characters, where the first is, and
    /// whether each is one byte.
    pieces: Vec<(u32, u32, bool)>,
    characters: Runs<'a>,
    paragraphs: Runs<'a>,
    /// By style number.
    kinds: HashMap<u16, Kind>,
    code_styles: Vec<u16>,
    fixed_fonts: Vec<bool>,
    default_font: u16,
    numbering: Numbering,

    text: String,
    text_format: Format,
    paragraph: Vec<Piece>,
    /// Open fields: the code of one before its result, the link of one in it.
    fields: Vec<Field>,
    cells: Vec<Cell>,
    cell: Cell,
    table: Rows,
    limits: Limits,
    out: Builder,
}

enum Field {
    Code(String),
    Result(Option<Link>),
}

impl<'a> Reader<'a> {
    fn new(main: &'a [u8], tables: &[u8], limits: &Limits) -> Result<Self> {
        let part = |index: usize| {
            let at = 154 + 8 * index;
            let (start, len) = u32_at(main, at)
                .zip(u32_at(main, at + 4))
                .ok_or(TRUNCATED)?;
            let (start, len) = (start as usize, len as usize);
            let end = start.checked_add(len).ok_or(TRUNCATED)?;
            tables.get(start..end).ok_or(TRUNCATED)
        };
        let count = u32_at(main, 76).ok_or(TRUNCATED)?;
        if count as usize > main.len() {
            return Err(Error::Corrupt("doc: more text than the file holds"));
        }
        let mut reader = Self {
            main,
            pieces: pieces(part(PIECES)?, count)?,
            characters: Runs::new(main, part(CHARACTERS)?, false)?,
            paragraphs: Runs::new(main, part(PARAGRAPHS)?, true)?,
            kinds: HashMap::new(),
            code_styles: Vec::new(),
            fixed_fonts: fixed_fonts(part(FONTS)?),
            default_font: 0,
            numbering: Numbering::default(),
            text: String::new(),
            text_format: Format::default(),
            paragraph: Vec::new(),
            fields: Vec::new(),
            cells: Vec::new(),
            cell: Cell::default(),
            table: Rows::default(),
            limits: *limits,
            out: Builder::default(),
        };
        reader.styles(part(STYLES)?);
        reader.numbering.uses = uses(part(USES)?);
        // The levels come after the table of lists, outside its length.
        let at = 154 + 8 * LISTS;
        if u32_at(main, at + 4).is_some_and(|len| len > 0) {
            let start = u32_at(main, at).ok_or(TRUNCATED)? as usize;
            reader.numbering.lists = lists(tables.get(start..).ok_or(TRUNCATED)?);
        }
        Ok(reader)
    }

    /// Reads which styles are for what. A damaged table ends early.
    fn styles(&mut self, table: &[u8]) {
        let Some(header) = u16_at(table, 0).map(usize::from) else {
            return;
        };
        let base = u16_at(table, 4).map_or(10, usize::from);
        self.default_font = u16_at(table, 14).unwrap_or(0);
        let mut at = 2 + header;
        for number in 0..u16::MAX {
            let Some(len) = u16_at(table, at).map(usize::from) else {
                return;
            };
            let Some(style) = table.get(at + 2..at + 2 + len) else {
                return;
            };
            at += 2 + len;
            let (Some(id), Some(class)) = (u16_at(style, 0), u16_at(style, 2)) else {
                continue;
            };
            let count = u16_at(style, base).map_or(0, usize::from);
            let name = style.get(base + 2..base + 2 + 2 * count).unwrap_or(&[]);
            let units = name
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]));
            let name: String = char::decode_utf16(units).filter_map(|c| c.ok()).collect();
            const CHARACTERS: u16 = 2;
            if class & 15 == CHARACTERS {
                if is_code_style(&name) {
                    self.code_styles.push(number);
                }
                continue;
            }
            // Word's own styles have the same number in all languages.
            let kind = match id & 0xFFF {
                level @ 1..=6 => Some(Kind::Heading(level as u8)),
                62 => Some(Kind::Heading(1)),
                _ => Kind::of_style(&name),
            };
            if let Some(kind) = kind {
                self.kinds.insert(number, kind);
            }
        }
    }

    fn read(mut self) -> Result<Builder> {
        let mut high = None;
        for (count, start, narrow) in std::mem::take(&mut self.pieces) {
            for index in 0..count {
                let at = start + if narrow { index } else { 2 * index };
                let unit = if narrow {
                    let &byte = self.main.get(at as usize).ok_or(TRUNCATED)?;
                    let text = decode_windows_1252(&[byte]);
                    text.chars().next().expect("one character") as u16
                } else {
                    u16_at(self.main, at as usize).ok_or(TRUNCATED)?
                };
                let first: Option<u16> = high.take();
                if (0xD800..0xDC00).contains(&unit) {
                    high = Some(unit);
                    continue;
                }
                for c in char::decode_utf16(first.into_iter().chain([unit])) {
                    self.char(c.unwrap_or(char::REPLACEMENT_CHARACTER), at)?;
                }
            }
        }
        self.end_run();
        if !self.paragraph.is_empty() {
            self.end_paragraph(&Paragraph::default())?;
        }
        self.end_table()?;
        Ok(self.out)
    }

    /// The character whose bytes are at `at`.
    fn char(&mut self, c: char, at: u32) -> Result<()> {
        let (run, changed) = self.characters.find(at);
        if changed {
            let changes = run.map_or(&[][..], |run| run.changes);
            let format = self.format(changes);
            if format != self.text_format {
                self.end_run();
                self.text_format = format;
            }
        }
        let format = self.text_format;
        match c {
            '\r' | '\u{0C}' | '\u{07}' => {
                self.end_run();
                let paragraph = self.paragraph_at(at);
                if c == '\u{07}' {
                    self.end_cell(&paragraph)?;
                } else {
                    self.end_paragraph(&paragraph)?;
                }
            }
            '\u{13}' => {
                self.end_run();
                self.fields.push(Field::Code(String::new()));
            }
            '\u{14}' => {
                self.end_run();
                if let Some(Field::Code(code)) = self.fields.pop() {
                    self.fields.push(Field::Result(hyperlink(&code)));
                }
            }
            '\u{15}' => {
                self.end_run();
                self.fields.pop();
            }
            _ if format.hidden && !self.in_code() => {}
            '\u{0B}' => {
                self.end_run();
                if !self.in_code() {
                    let link = self.link();
                    self.paragraph.push(Piece::Break { link });
                }
            }
            _ if format.special => self.text.extend(format.symbol),
            '\u{1E}' => self.text.push('\u{2011}'),
            '\t' | ' '.. => self.text.push(c),
            _ => {}
        }
        Ok(())
    }

    fn in_code(&self) -> bool {
        self.fields
            .iter()
            .any(|field| matches!(field, Field::Code(_)))
    }

    /// The link of the innermost field that has one.
    fn link(&self) -> Option<Link> {
        self.fields.iter().rev().find_map(|field| match field {
            Field::Result(link) => link.clone(),
            Field::Code(_) => None,
        })
    }

    fn format(&self, bytes: &[u8]) -> Format {
        let mut format = Format::default();
        let fixed = |font: u16| self.fixed_fonts.get(usize::from(font)) == Some(&true);
        for (code, operand) in changes(bytes) {
            // 0 and 1, and with the upper bit, the style's own and its opposite.
            let on = matches!(operand.first(), Some(1 | 0x81));
            let number = u16_at(operand, 0).unwrap_or(0);
            match code {
                0x0835 => format.bold = on,
                0x0836 => format.italic = on,
                0x083C | 0x0800 => format.hidden |= on,
                0x0855 => format.special = on,
                0x4A30 => format.code |= self.code_styles.contains(&number),
                // In a document all in a monospace font, that says nothing.
                0x4A4F => format.code |= fixed(number) && !fixed(self.default_font),
                0x6A09 => {
                    let symbol = u16_at(operand, 2).unwrap_or(0);
                    format.symbol = char::from_u32(u32::from(symbol)).map(|c| match c {
                        '\u{F0B7}' => '\u{2022}',
                        c => c,
                    });
                }
                _ => {}
            }
        }
        format
    }

    fn paragraph_at(&mut self, at: u32) -> Paragraph {
        let mut paragraph = Paragraph::default();
        let Some(run) = self.paragraphs.find(at).0 else {
            return paragraph;
        };
        paragraph.style = run.style;
        for (code, operand) in changes(run.changes) {
            let byte = operand.first().copied().unwrap_or(0);
            let number = u16_at(operand, 0).unwrap_or(0);
            match code {
                0x4600 => paragraph.style = number,
                0x2640 => paragraph.outline = Some(byte),
                0x460B => paragraph.list = number,
                0x260A => paragraph.level = byte.min(8),
                0x2416 => paragraph.in_table = byte != 0,
                0x2417 => paragraph.ends_row = byte != 0,
                0x3404 => paragraph.layout.header = byte != 0,
                // The kind of line, in its old and new forms.
                0x6426 => paragraph.rule = operand.get(1).is_some_and(|&line| line != 0),
                0xC650 => paragraph.rule = operand.get(5).is_some_and(|&line| line != 0),
                0xD608 => {
                    // Its cells' edges, then 20 bytes for each cell.
                    let cells = usize::from(byte);
                    let edges = (0..=cells).map_while(|at| u16_at(operand, 1 + 2 * at));
                    let own = operand.get(1 + 2 * (cells + 1)..).unwrap_or(&[]);
                    let own = || own.chunks_exact(20).map(|cell| cell[0]);
                    let merged: Vec<bool> = own().map(|flags| flags & 3 != 0).collect();
                    let cover = |(at, flags): (usize, u8)| match flags >> 5 & 3 {
                        _ if at > 0 && merged[at] && merged[at - 1] => Cover::Before,
                        1 => Cover::Above,
                        _ => Cover::Nothing,
                    };
                    let layout = &mut paragraph.layout;
                    layout.edges = edges.map(|edge| i32::from(edge as i16)).collect();
                    layout.covers = own().enumerate().map(cover).collect();
                }
                _ => {}
            }
        }
        paragraph
    }

    /// Puts the text so far in the paragraph, or in the code of a field.
    fn end_run(&mut self) {
        let text = std::mem::take(&mut self.text);
        if text.is_empty() {
            return;
        }
        if let Some(Field::Code(code)) = self.fields.last_mut() {
            code.push_str(&text);
            return;
        }
        if self.in_code() {
            return;
        }
        let Format {
            bold, italic, code, ..
        } = self.text_format;
        let link = self.link();
        self.paragraph.push(Piece::Text {
            text,
            bold,
            italic,
            code,
            link,
        });
    }

    fn end_paragraph(&mut self, paragraph: &Paragraph) -> Result<()> {
        let pieces = std::mem::take(&mut self.paragraph);
        if paragraph.in_table {
            self.cell.paragraph(pieces, None);
            return Ok(());
        }
        self.end_table()?;
        let kind = self.kinds.get(&paragraph.style).copied();
        let level = u32::from(paragraph.level);
        let item = self.numbering.item(i32::from(paragraph.list), level);
        let item = item.as_ref();
        let item = item.map(|(num, start)| (level, num.as_str(), *start));
        self.out
            .direct(kind, paragraph.outline, paragraph.rule, item, pieces);
        Ok(())
    }

    fn end_cell(&mut self, paragraph: &Paragraph) -> Result<()> {
        if paragraph.ends_row {
            self.end_row(&paragraph.layout);
            return Ok(());
        }
        let inside = Paragraph {
            in_table: true,
            ..Paragraph::default()
        };
        self.end_paragraph(&inside)?;
        self.cells.push(std::mem::take(&mut self.cell));
        Ok(())
    }

    fn end_row(&mut self, layout: &Layout) {
        let mut cells = std::mem::take(&mut self.cells);
        if layout.header {
            for cell in &mut cells {
                drop_look(&mut cell.pieces, true);
            }
        }
        if !cells.is_empty() {
            self.table.push(cells, layout);
        }
    }

    fn end_table(&mut self) -> Result<()> {
        // Text the file has in no cell or row.
        if !self.cell.pieces.is_empty() {
            self.cells.push(std::mem::take(&mut self.cell));
        }
        let above = Layout {
            edges: self.table.edges().to_vec(),
            ..Layout::default()
        };
        self.end_row(&above);
        if !self.table.is_empty() {
            if let Some(table) = self.table.end(&self.limits)? {
                self.out.block(table);
            }
        }
        Ok(())
    }
}

/// The pieces of the first `count` characters.
fn pieces(mut table: &[u8], count: u32) -> Result<Vec<(u32, u32, bool)>> {
    // Property changes, then the pieces.
    let table = loop {
        match table {
            [1, rest @ ..] => {
                let len = usize::from(u16_at(rest, 0).ok_or(TRUNCATED)?);
                table = rest.get(2 + len..).ok_or(TRUNCATED)?;
            }
            [2, rest @ ..] => {
                let len = u32_at(rest, 0).ok_or(TRUNCATED)? as usize;
                break rest
                    .get(4..)
                    .and_then(|rest| rest.get(..len))
                    .ok_or(TRUNCATED)?;
            }
            _ => return Err(Error::Corrupt("doc: no table of pieces")),
        }
    };
    let total = table.len().saturating_sub(4) / 12;
    let mut pieces = Vec::with_capacity(total);
    for piece in 0..total {
        let edge = |at: usize| u32_at(table, 4 * at).ok_or(TRUNCATED);
        let (start, end) = (edge(piece)?, edge(piece + 1)?.min(count));
        if start >= count {
            break;
        }
        let len = end.checked_sub(start);
        let len = len.ok_or(Error::Corrupt("doc: bad table of pieces"))?;
        let place = u32_at(table, 4 * (total + 1) + 8 * piece + 2).ok_or(TRUNCATED)?;
        const NARROW: u32 = 1 << 30;
        let at = place & (NARROW - 1);
        pieces.push(match place & NARROW != 0 {
            true => (len, at / 2, true),
            false => (len, at, false),
        });
    }
    Ok(pieces)
}

/// Whether each font is monospace.
fn fixed_fonts(table: &[u8]) -> Vec<bool> {
    let mut fonts = Vec::new();
    let mut rest = table.get(4..).unwrap_or(&[]);
    while let [len, after @ ..] = rest {
        let Some((font, after)) = after.split_at_checked(usize::from(*len)) else {
            break;
        };
        rest = after;
        let look = font.first().copied().unwrap_or(0);
        let units = font.get(39..).unwrap_or(&[]).chunks_exact(2);
        let units = units.map(|b| u16::from_le_bytes([b[0], b[1]]));
        let name = char::decode_utf16(units.take_while(|&unit| unit != 0));
        let name: String = name.filter_map(|c| c.ok()).collect();
        // Its pitch, and its family.
        let fixed = look & 3 == 1 || look >> 4 & 7 == 3;
        fonts.push(fixed || MONOSPACE.contains(&name.to_ascii_lowercase().as_str()));
    }
    fonts
}

/// The level that starts `table`, and where the next one does.
fn level(table: &[u8]) -> Option<(Level, usize)> {
    const BULLET: u8 = 23;
    const NONE: u8 = 255;
    let start = u32_at(table, 0)? as i32;
    let kind = *table.get(4)?;
    let changes = usize::from(*table.get(24)?) + usize::from(*table.get(25)?);
    let text = usize::from(u16_at(table, 28 + changes)?);
    let level = Level {
        bullet: matches!(kind, BULLET | NONE),
        start: start.max(0) as u64,
    };
    Some((level, 28 + changes + 2 + 2 * text))
}

/// The levels of each list by its id. A damaged table ends early.
fn lists(table: &[u8]) -> HashMap<i32, Vec<Level>> {
    let mut lists = HashMap::new();
    let count = u16_at(table, 0).map_or(0, usize::from);
    let mut at = 2 + 28 * count;
    for list in 0..count {
        let own = 2 + 28 * list;
        let (Some(id), Some(flags)) = (u32_at(table, own), table.get(own + 26)) else {
            break;
        };
        let mut levels = Vec::new();
        for _ in 0..if flags & 1 != 0 { 1 } else { 9 } {
            let Some((level, len)) = table.get(at..).and_then(level) else {
                return lists;
            };
            levels.push(level);
            at += len;
        }
        lists.insert(id as i32, levels);
    }
    lists
}

/// The uses of lists, numbered from 1: the list of each, and its own first
/// numbers. A damaged table ends early.
fn uses(table: &[u8]) -> HashMap<i32, (i32, HashMap<u32, u64>)> {
    let mut out = HashMap::new();
    let count = u32_at(table, 0).unwrap_or(0) as usize;
    let mut at = count.saturating_mul(16).saturating_add(4);
    for list in 0..count {
        let own = 4 + 16 * list;
        let (Some(id), Some(&levels)) = (u32_at(table, own), table.get(own + 12)) else {
            break;
        };
        let mut starts = HashMap::new();
        at = at.saturating_add(4);
        for _ in 0..levels {
            let field = |offset: usize| u32_at(table, at.checked_add(offset)?);
            let Some((start, flags)) = field(0).zip(field(4)) else {
                break;
            };
            at += 8;
            let mut start = u64::from(start);
            // Has a level of its own.
            if flags & 0x20 != 0 {
                let Some((own, len)) = table.get(at..).and_then(level) else {
                    break;
                };
                (start, at) = (own.start, at + len);
            }
            if flags & 0x30 != 0 {
                starts.insert(flags & 15, start);
            }
        }
        out.insert(list as i32 + 1, (id as i32, starts));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page whose one paragraph has its changes in the last bytes, cut
    /// before their length ends.
    #[test]
    fn paragraph_changes_cut_by_the_end_of_the_page() {
        let mut page = [0u8; 512];
        page[8] = 255;
        page[511] = 1;
        for len in [0, 1] {
            page[510] = len;
            let runs = Runs::new(&page, &[0; 12], true);
            assert!(matches!(runs, Err(Error::Corrupt(_))), "{len}");
        }
    }
}
