//! RTF (Microsoft's Rich Text Format, 1.9.1) into the document IR.

use std::collections::HashMap;
use std::rc::Rc;

use primateria_core::{
    text::decode_windows_1252, Align, DecodeContext, Decoder, Document, Error, Limits, Object,
    Result,
};

use crate::codepage;
use crate::docx::{drop_look, is_code_style, Builder, Cell, Kind, Link, Piece, MONOSPACE};
use crate::edges::{Cover, Layout, Rows};
use crate::numbering::{Level, Numbering};
use crate::pptx::Lists;

/// Decodes the body text, as the DOCX decoder does: headings by style (`heading 1`
/// to `6`, `Title`) or outline level, quotes and code by style, lists (Word's
/// tables of lists, or the older ones WordPad writes), tables with their merged
/// cells and the alignment that all the paragraphs of a column have, bold, italic,
/// code (a monospace font), links, line breaks and tabs; an empty paragraph with a
/// line below it is a thematic break. Text comes from Unicode escapes, or from the
/// single-byte code page of its font or of the file. Left out: hidden and deleted
/// text, headers, footers, footnotes, comments, pictures and text boxes.
///
/// Errors: `Corrupt("rtf: ...")` for a damaged file; `UnsupportedFeature` for
/// text in a multi-byte code page (Chinese, Japanese, Korean) with no Unicode
/// beside it; `LimitExceeded("data nodes")` for more covered table cells than the
/// data node limit.
#[derive(Debug, Default, Clone, Copy)]
pub struct RtfDecoder;

impl Decoder for RtfDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        if !input.starts_with(b"{\\rtf") {
            return Err(Error::Corrupt("rtf: not an RTF file"));
        }
        let mut reader = Reader {
            input,
            page: 1252,
            limits: *limits,
            ..Reader::default()
        };
        reader.read()?;
        Ok(Object::Document(Document {
            blocks: reader.out.finish(limits)?,
        }))
    }
}

/// What the text of a group is for.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum Place {
    #[default]
    Body,
    Skip,
    Fonts,
    Styles,
    Lists,
    Overrides,
    /// A field's code.
    Field,
    /// The numbering of the paragraph, before Word 97.
    Bullet,
}

/// What a group sets and its end takes back.
#[derive(Debug, Clone, Default)]
struct State {
    place: Place,
    paragraph: Paragraph,
    bold: bool,
    italic: bool,
    hidden: bool,
    font: Option<i32>,
    /// The character style.
    style: Option<i32>,
    link: Option<Rc<Link>>,
    /// How many characters after a Unicode escape stand in for it.
    stand_ins: usize,
}

#[derive(Debug, Clone, Copy, Default)]
struct Paragraph {
    style: i32,
    outline: Option<u8>,
    /// List override, and level in it.
    list: Option<i32>,
    level: u32,
    /// In a list of before Word 97: `Some(None)` for a bullet, else the first
    /// number.
    bullet: Option<Option<u64>>,
    in_table: bool,
    side: Option<Align>,
    rule: bool,
}

#[derive(Debug, Default)]
struct Font {
    /// `None` is the page of the file.
    page: Option<u32>,
    symbols: bool,
    fixed: bool,
}

/// The formatting of the text being read.
#[derive(Debug, Default, PartialEq)]
struct Format {
    bold: bool,
    italic: bool,
    code: bool,
    link: Option<Rc<Link>>,
}

#[derive(Default)]
struct Reader<'a> {
    input: &'a [u8],
    at: usize,
    state: State,
    /// The states of the groups around this one.
    outer: Vec<State>,
    /// The code page of the file.
    page: u32,
    default_font: i32,
    fonts: HashMap<i32, Font>,
    paragraph_styles: HashMap<i32, Kind>,
    code_styles: Vec<i32>,
    numbering: Numbering,

    /// The entry of a table being read: its number, whether it is a character
    /// style's, its name, its levels and their overrides.
    entry: i32,
    of_characters: bool,
    name: String,
    levels: Vec<Level>,
    starts: HashMap<u32, u64>,
    /// Which of the entry's levels is being read, from 1.
    level: u32,

    /// `\*`: the group is to be skipped when its first word is unknown.
    optional: bool,
    /// Characters yet to pass over after a Unicode escape.
    passing: usize,
    /// The first half of a character beyond the first plane.
    surrogate: Option<u16>,
    code: String,
    bullet: Option<Option<u64>>,

    text: String,
    format: Format,
    /// The state may no longer give `format`.
    stale: bool,
    pieces: Vec<Piece>,
    old_lists: Lists,
    table: Rows,
    /// The cells of the row so far, the one being read, how the row is laid out, and
    /// what covers the next cell of it.
    row: Vec<Cell>,
    cell: Cell,
    layout: Layout,
    cover: Cover,
    limits: Limits,
    out: Builder,
}

const TRUNCATED: Error = Error::Corrupt("rtf: group has no end");

impl Reader<'_> {
    fn read(&mut self) -> Result<()> {
        self.state.stand_ins = 1;
        loop {
            let Some(&byte) = self.input.get(self.at) else {
                return Err(TRUNCATED);
            };
            self.at += 1;
            match byte {
                b'{' => {
                    self.passing = 0;
                    self.outer.push(self.state.clone());
                    self.limits.check_data_depth(self.outer.len() as u32)?;
                }
                b'}' => {
                    self.passing = 0;
                    self.optional = false;
                    let Some(outer) = self.outer.pop() else {
                        return Err(Error::Corrupt("rtf: group ends before it starts"));
                    };
                    let inner = std::mem::replace(&mut self.state, outer);
                    self.stale = true;
                    if inner.place != self.state.place {
                        self.end_place(inner.place);
                    }
                    if self.outer.is_empty() {
                        break;
                    }
                }
                b'\\' => self.control()?,
                b'\r' | b'\n' | 0 => {}
                _ => self.byte(byte)?,
            }
        }
        if !self.pieces.is_empty() || !self.text.is_empty() {
            self.end_paragraph()?;
        }
        self.end_table()
    }

    /// A control word or symbol, past its backslash.
    fn control(&mut self) -> Result<()> {
        let rest = &self.input[self.at..];
        let len = rest.iter().take_while(|b| b.is_ascii_alphabetic()).count();
        if len == 0 {
            let &symbol = rest.first().ok_or(TRUNCATED)?;
            self.at += 1;
            return self.symbol(symbol);
        }
        let word = std::str::from_utf8(&rest[..len]).expect("ASCII letters");
        let mut end = len;
        let negative = rest.get(end) == Some(&b'-');
        end += usize::from(negative);
        let digits = rest[end..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        let mut number = None;
        if digits > 0 {
            let value = rest[end..end + digits].iter().fold(0i32, |value, digit| {
                let digit = i32::from(digit - b'0');
                value.saturating_mul(10).saturating_add(digit)
            });
            number = Some(if negative { -value } else { value });
            end += digits;
        } else {
            end = len;
        }
        end += usize::from(rest.get(end) == Some(&b' '));
        self.at += end;
        if word == "bin" {
            self.at = self.at.saturating_add(number.unwrap_or(0).max(0) as usize);
            return Ok(());
        }
        if self.passing > 0 {
            self.passing -= 1;
            return Ok(());
        }
        self.word(word, number)
    }

    fn symbol(&mut self, symbol: u8) -> Result<()> {
        match symbol {
            b'*' => self.optional = true,
            b'\'' => {
                let digit = |at: usize| char::from(*self.input.get(at)?).to_digit(16);
                let byte = digit(self.at).zip(digit(self.at + 1));
                let (high, low) = byte.ok_or(Error::Corrupt("rtf: bad character code"))?;
                self.at += 2;
                self.byte((high << 4 | low) as u8)?;
            }
            b'\r' | b'\n' => self.word("par", None)?,
            b'~' => self.char('\u{A0}'),
            b'_' => self.char('\u{2011}'),
            b'\\' | b'{' | b'}' => self.char(char::from(symbol)),
            b'\t' => self.char('\t'),
            // An optional hyphen, and marks of index entries.
            _ => {}
        }
        Ok(())
    }

    fn word(&mut self, word: &str, number: Option<i32>) -> Result<()> {
        let optional = std::mem::take(&mut self.optional);
        if self.state.place == Place::Skip {
            return Ok(());
        }
        let on = number != Some(0);
        let value = number.unwrap_or(0);
        let place = match word {
            "fonttbl" => Place::Fonts,
            "stylesheet" => Place::Styles,
            "listtable" => Place::Lists,
            "listoverridetable" => Place::Overrides,
            "fldinst" => {
                self.code.clear();
                Place::Field
            }
            "pn" => {
                self.bullet = None;
                Place::Bullet
            }
            "info" | "pict" | "colortbl" | "filetbl" | "listtext" | "pntext" | "nonesttables"
            | "header" | "headerl" | "headerr" | "headerf" | "footer" | "footerl" | "footerr"
            | "footerf" | "footnote" | "ftnsep" | "ftnsepc" | "ftncn" | "aftnsep" | "aftnsepc"
            | "aftncn" | "annotation" | "shprslt" | "xe" | "tc" | "tcn" | "rxe" => Place::Skip,
            "cs" if self.state.place == Place::Styles => Place::Styles,
            _ if optional => Place::Skip,
            _ => self.state.place,
        };
        self.state.place = place;
        match place {
            Place::Body => self.body_word(word, value, on)?,
            Place::Fonts => {
                let font = self.fonts.entry(self.entry).or_default();
                match word {
                    "f" => self.entry = value,
                    "fmodern" => font.fixed = true,
                    "fprq" => font.fixed |= value == 1,
                    "cpg" => font.page = u32::try_from(value).ok(),
                    "fcharset" => {
                        font.symbols = value == 2;
                        font.page = charset_page(value).or(font.page);
                    }
                    _ => {}
                }
            }
            Place::Styles => match word {
                "s" | "cs" => (self.entry, self.of_characters) = (value, word == "cs"),
                // Of tables and sections.
                "ts" | "ds" => self.state.place = Place::Skip,
                _ => {}
            },
            Place::Lists => match word {
                "list" => self.levels.clear(),
                "listlevel" => self.levels.push(Level {
                    bullet: false,
                    start: 1,
                }),
                "listid" => {
                    let levels = std::mem::take(&mut self.levels);
                    self.numbering.lists.insert(value, levels);
                }
                "levelnfc" | "levelnfcn" => {
                    const BULLET: i32 = 23;
                    const NONE: i32 = 255;
                    if let Some(level) = self.levels.last_mut() {
                        level.bullet = matches!(value, BULLET | NONE);
                    }
                }
                "levelstartat" => {
                    if let Some(level) = self.levels.last_mut() {
                        level.start = value.max(0) as u64;
                    }
                }
                _ => {}
            },
            Place::Overrides => match word {
                "listoverride" => {
                    self.starts.clear();
                    self.level = 0;
                }
                "listid" => self.entry = value,
                "lfolevel" => self.level += 1,
                "levelstartat" if self.level > 0 => {
                    self.starts.insert(self.level - 1, value.max(0) as u64);
                }
                "ls" => {
                    let starts = std::mem::take(&mut self.starts);
                    self.numbering.uses.insert(value, (self.entry, starts));
                }
                _ => {}
            },
            Place::Bullet => match word {
                "pnlvlblt" => self.bullet = Some(None),
                "pnlvl" | "pnlvlbody" => self.bullet = Some(Some(1)),
                "pnstart" => {
                    if let Some(Some(start)) = &mut self.bullet {
                        *start = value.max(0) as u64;
                    }
                }
                _ => {}
            },
            Place::Field | Place::Skip => {}
        }
        Ok(())
    }

    fn body_word(&mut self, word: &str, value: i32, on: bool) -> Result<()> {
        self.stale = true;
        let state = &mut self.state;
        match word {
            "ansicpg" => self.page = u32::try_from(value).unwrap_or(1252),
            "mac" => self.page = 10_000,
            "pc" => self.page = 437,
            "pca" => self.page = 850,
            "deff" => self.default_font = value,

            "plain" => {
                (state.bold, state.italic, state.hidden) = (false, false, false);
                (state.font, state.style) = (None, None);
            }
            "b" => state.bold = on,
            "i" => state.italic = on,
            "v" | "deleted" => state.hidden = on,
            "f" => state.font = Some(value),
            "cs" => state.style = Some(value),
            "uc" => state.stand_ins = value.max(0) as usize,

            "pard" => state.paragraph = Paragraph::default(),
            "s" => state.paragraph.style = value,
            "outlinelevel" => state.paragraph.outline = u8::try_from(value).ok(),
            "ls" => state.paragraph.list = Some(value).filter(|&list| list != 0),
            "ilvl" => state.paragraph.level = value.clamp(0, 8) as u32,
            "intbl" => state.paragraph.in_table = true,
            "ql" => state.paragraph.side = Some(Align::Left),
            "qc" => state.paragraph.side = Some(Align::Center),
            "qr" => state.paragraph.side = Some(Align::Right),
            "qj" | "qd" => state.paragraph.side = None,
            "brdrb" => state.paragraph.rule = true,

            "trowd" => {
                self.cover = Cover::Nothing;
                self.layout = Layout {
                    edges: vec![0],
                    ..Layout::default()
                };
            }
            "trhdr" => self.layout.header = true,
            "trleft" => {
                if let Some(edge) = self.layout.edges.first_mut() {
                    *edge = value;
                }
            }
            "clmrg" => self.cover = Cover::Before,
            "clvmrg" if self.cover == Cover::Nothing => self.cover = Cover::Above,
            "cellx" => {
                self.layout.edges.push(value);
                self.layout.covers.push(std::mem::take(&mut self.cover));
            }
            "cell" => {
                self.state.paragraph.in_table = true;
                self.end_paragraph()?;
                self.row.push(std::mem::take(&mut self.cell));
            }
            "row" => self.end_row(),
            "par" | "sect" | "nestcell" => self.end_paragraph()?,

            "line" => {
                self.end_run();
                let link = self.state.link.as_deref().cloned();
                self.pieces.push(Piece::Break { link });
            }
            "tab" => self.char('\t'),
            "emdash" => self.char('\u{2014}'),
            "endash" => self.char('\u{2013}'),
            "emspace" => self.char('\u{2003}'),
            "enspace" => self.char('\u{2002}'),
            "qmspace" => self.char('\u{2005}'),
            "bullet" => self.char('\u{2022}'),
            "lquote" => self.char('\u{2018}'),
            "rquote" => self.char('\u{2019}'),
            "ldblquote" => self.char('\u{201C}'),
            "rdblquote" => self.char('\u{201D}'),
            "u" => {
                self.unicode(value as u16);
                self.passing = self.state.stand_ins;
            }
            _ => {}
        }
        Ok(())
    }

    /// The end of a group whose text was for `place`, unlike the one around it.
    fn end_place(&mut self, place: Place) {
        match place {
            Place::Field => {
                if let Some(link) = hyperlink(&self.code) {
                    self.state.link = Some(Rc::new(link));
                }
            }
            Place::Bullet => self.state.paragraph.bullet = self.bullet,
            _ => {}
        }
    }

    /// A character in the code page of its font.
    fn byte(&mut self, byte: u8) -> Result<()> {
        if self.passing > 0 {
            self.passing -= 1;
            return Ok(());
        }
        if matches!(
            self.state.place,
            Place::Skip | Place::Lists | Place::Overrides
        ) {
            return Ok(());
        }
        let font = match self.state.place {
            Place::Body => self
                .fonts
                .get(&self.state.font.unwrap_or(self.default_font)),
            _ => None,
        };
        let page = font.and_then(|font| font.page).unwrap_or(self.page);
        self.char(match byte {
            // Word's own mapping of the fonts that have no letters.
            0xB7 if font.is_some_and(|font| font.symbols) => '\u{2022}',
            0x20.. if font.is_some_and(|font| font.symbols) => {
                char::from_u32(0xF000 + u32::from(byte)).expect("in the private area")
            }
            0..=0x7F => char::from(byte),
            _ if page == 1252 => decode_windows_1252(&[byte]).chars().next().expect("one"),
            _ => match codepage::upper(page) {
                Some(upper) => upper.chars().nth(usize::from(byte - 0x80)).expect("128"),
                // Only names of fonts and styles can do without.
                None if self.state.place != Place::Body => char::REPLACEMENT_CHARACTER,
                None => {
                    return Err(Error::UnsupportedFeature(
                        "rtf: text in a multi-byte code page",
                    ))
                }
            },
        });
        Ok(())
    }

    /// Half or all of a character of UTF-16.
    fn unicode(&mut self, unit: u16) {
        let high = self.surrogate.take();
        if (0xD800..0xDC00).contains(&unit) {
            self.surrogate = Some(unit);
            return;
        }
        let pair = high.into_iter().chain([unit]);
        for c in char::decode_utf16(pair) {
            self.char(c.unwrap_or(char::REPLACEMENT_CHARACTER));
        }
    }

    fn char(&mut self, c: char) {
        match self.state.place {
            Place::Body if self.state.hidden => {}
            Place::Body => {
                if std::mem::take(&mut self.stale) {
                    let format = self.format();
                    if format != self.format {
                        self.end_run();
                        self.format = format;
                    }
                }
                self.text.push(c);
            }
            Place::Field => self.code.push(c),
            Place::Fonts if c == ';' => {
                let name = std::mem::take(&mut self.name).trim().to_ascii_lowercase();
                let font = self.fonts.entry(self.entry).or_default();
                font.fixed |= MONOSPACE.contains(&name.as_str());
            }
            Place::Styles if c == ';' => {
                let name = std::mem::take(&mut self.name);
                if self.of_characters {
                    if is_code_style(name.trim()) {
                        self.code_styles.push(self.entry);
                    }
                } else if let Some(kind) = Kind::of_style(name.trim()) {
                    self.paragraph_styles.insert(self.entry, kind);
                }
                // The normal style is written without a number.
                (self.entry, self.of_characters) = (0, false);
            }
            Place::Fonts | Place::Styles => self.name.push(c),
            _ => {}
        }
    }

    fn format(&self) -> Format {
        let state = &self.state;
        let fixed = |font: i32| self.fonts.get(&font).is_some_and(|font| font.fixed);
        // In a file all in a monospace font, that says nothing.
        let code = state.font.is_some_and(fixed) && !fixed(self.default_font);
        Format {
            bold: state.bold,
            italic: state.italic,
            code: code
                || state
                    .style
                    .is_some_and(|style| self.code_styles.contains(&style)),
            link: state.link.clone(),
        }
    }

    /// Puts the text so far in the paragraph.
    fn end_run(&mut self) {
        if !self.text.is_empty() {
            self.pieces.push(Piece::Text {
                text: std::mem::take(&mut self.text),
                bold: self.format.bold,
                italic: self.format.italic,
                code: self.format.code,
                link: self.format.link.as_deref().cloned(),
            });
        }
    }

    fn end_paragraph(&mut self) -> Result<()> {
        self.end_run();
        let mut pieces = std::mem::take(&mut self.pieces);
        let paragraph = self.state.paragraph;
        if paragraph.in_table {
            if self.layout.header {
                drop_look(&mut pieces, true);
            }
            self.cell.paragraph(pieces, paragraph.side);
            return Ok(());
        }
        self.end_table()?;
        let kind = self.paragraph_styles.get(&paragraph.style).copied();
        if let (None, Some(start)) = (kind, paragraph.bullet) {
            let content = crate::docx::inlines(pieces);
            if !content.is_empty() {
                self.old_lists.item(0, start, content, &mut self.out);
            }
            return Ok(());
        }
        self.old_lists.end(&mut self.out);
        let numbering = &mut self.numbering;
        let item = paragraph.list.map(|list| {
            let item = numbering.item(list, paragraph.level);
            item.unwrap_or_else(|| (String::new(), None))
        });
        let item = item.as_ref();
        let item = item.map(|(num, start)| (paragraph.level, num.as_str(), *start));
        self.out
            .direct(kind, paragraph.outline, paragraph.rule, item, pieces);
        Ok(())
    }

    fn end_row(&mut self) {
        if !self.row.is_empty() {
            let cells = std::mem::take(&mut self.row);
            self.table.push(cells, &self.layout);
        }
    }

    fn end_table(&mut self) -> Result<()> {
        // Text the file has in no cell or row.
        if !self.cell.pieces.is_empty() {
            self.row.push(std::mem::take(&mut self.cell));
        }
        self.end_row();
        if self.table.is_empty() {
            return Ok(());
        }
        if let Some(table) = self.table.end(&self.limits)? {
            self.old_lists.end(&mut self.out);
            self.out.block(table);
        }
        Ok(())
    }
}

/// The code page of a font's character set; `None` for that of the file.
fn charset_page(charset: i32) -> Option<u32> {
    Some(match charset {
        77 => 10_000,
        128 => 932,
        129 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        255 => 437,
        _ => return None,
    })
}

/// The target and tooltip of a `HYPERLINK "address" \l "place" \o "tooltip"`
/// field; `None` for another one.
pub(crate) fn hyperlink(code: &str) -> Option<Link> {
    let mut rest = code.trim_start().strip_prefix("HYPERLINK")?;
    let (mut url, mut title, mut switch) = (String::new(), String::new(), None);
    loop {
        rest = rest.trim_start();
        let mut chars = rest.chars();
        let word = match chars.next() {
            None => break,
            Some('\\') => {
                switch = chars.next();
                rest = chars.as_str();
                continue;
            }
            Some('"') => {
                let mut word = String::new();
                while let Some(c) = chars.next().filter(|&c| c != '"') {
                    // A backslash keeps the character after it as it is.
                    word.push(if c == '\\' {
                        chars.next().unwrap_or(c)
                    } else {
                        c
                    });
                }
                rest = chars.as_str();
                word
            }
            Some(_) => {
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                let (word, after) = rest.split_at(end);
                rest = after;
                word.to_owned()
            }
        };
        match switch.take() {
            Some('l') => url = format!("{url}#{word}"),
            Some('o') => title = word,
            // The frame to open it in.
            Some('t') => {}
            _ => url = word,
        }
    }
    (!url.is_empty()).then_some((url, title))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hyperlink_fields() {
        let link = |code| hyperlink(code).map(|(url, title)| format!("{url}|{title}"));
        let whole = r#" HYPERLINK "https://example.org/a b" \l "part" \o "Say \"hi\"" "#;
        assert_eq!(
            link(whole).as_deref(),
            Some("https://example.org/a b#part|Say \"hi\"")
        );
        assert_eq!(link(r#"HYPERLINK \l "top""#).as_deref(), Some("#top|"));
        assert_eq!(
            link(r#"HYPERLINK "C:\\a\\b.txt" \t "_blank""#).as_deref(),
            Some("C:\\a\\b.txt|")
        );
        assert_eq!(link("HYPERLINK bare \\n").as_deref(), Some("bare|"));
        assert_eq!(link("PAGE"), None);
    }

    #[test]
    fn every_code_page_has_128_characters() {
        for page in [
            437, 850, 874, 1250, 1251, 1253, 1254, 1255, 1256, 1257, 1258, 10_000,
        ] {
            assert_eq!(
                codepage::upper(page).unwrap().chars().count(),
                128,
                "{page}"
            );
        }
    }
}
