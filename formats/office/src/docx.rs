//! DOCX documents (ECMA-376 WordprocessingML) into the document IR.

use std::collections::HashMap;

use primateria_core::picture::pixels;
use primateria_core::table::TableBuilder;
use primateria_core::{
    Align, Block, DecodeContext, Decoder, Document, Error, Inline, Limits, Object, Result,
};

use crate::media::{cropped, extent, Size};
use crate::pptx::{Package, Relationships};
use crate::xml::{attr, Token, Tokens};

/// Decodes the main document's text: paragraphs; headings, quotes and code blocks
/// by paragraph style (the style's name: `heading 1` to `heading 6` or `Title`;
/// `Quote`, `Intense Quote` or `Block Text`; `Source Code`, `HTML Preformatted` or
/// `Plain Text`; so translated style ids work; and LibreOffice's `Block Quotation`
/// and `Preformatted Text`, in English or Brazilian Portuguese, since LibreOffice
/// writes its interface's names); numbered and bulleted paragraphs as nested lists
/// (ordered unless the level's format is `bullet`); bold, italic and code runs (a
/// `Verbatim Char`, `HTML Code` or LibreOffice `Source Text` style, or a monospace
/// font); hyperlinks to external targets; line breaks and tabs; a horizontal line
/// (an empty paragraph with a bottom border, or a VML `hr` rule) as a thematic
/// break; tables, a cell's paragraphs joined by line breaks, the first row a header
/// when it repeats (`w:tblHeader`) or the table's look formats it (`w:tblLook`
/// first row, as pandoc reads it), with merged cells (`w:gridSpan`, `w:vMerge`) and
/// the alignment that all the paragraphs of a column have; a nested table's text
/// runs into its cell. A picture is a `data:` URL with its description and size,
/// but for the size of a cropped one, which comes whole. Left out: headers,
/// footers, footnotes, comments, text boxes, shapes and charts, deleted text and
/// field codes (their displayed results stay).
///
/// Errors: `Corrupt("office: ...")`/`Corrupt("zip: ...")` for a damaged
/// package; core's `check_data_depth` for list nesting;
/// `LimitExceeded("data nodes")` for more covered table cells than the data node
/// limit.
#[derive(Debug, Default, Clone, Copy)]
pub struct DocxDecoder;

const MAIN: &str = "word/document.xml";

impl Decoder for DocxDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let mut package = Package::open(input, limits)?;
        let document = package
            .part(MAIN)?
            .ok_or(Error::Corrupt("docx: no word/document.xml"))?;
        let rels = package.relationships(MAIN)?;
        let styles = match package.part("word/styles.xml")? {
            Some(bytes) => styles(&bytes)?,
            None => Styles::default(),
        };
        let numbering = match package.part("word/numbering.xml")? {
            Some(bytes) => numbering(&bytes)?,
            None => Numbering::default(),
        };
        let mut builder = Builder::default();
        walk(
            &document,
            &rels,
            &mut package,
            &styles,
            &numbering,
            &mut builder,
        )?;
        Ok(Object::Document(Document {
            blocks: builder.finish(limits)?,
        }))
    }
}

/// What a paragraph style makes of its paragraphs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Heading(u8),
    Quote,
    Code,
}

impl Kind {
    /// What a paragraph style's (English) name says it is for.
    pub(crate) fn of_style(name: &str) -> Option<Kind> {
        let name = name.to_ascii_lowercase();
        match name.as_str() {
            "title" => Some(Kind::Heading(1)),
            // LibreOffice names its own styles in its interface language:
            // English (`Quotations` in older versions) and pt-BR.
            "quote" | "intense quote" | "block text" | "quotations" | "block quotation"
            | "bloco de citação" => Some(Kind::Quote),
            "source code"
            | "html preformatted"
            | "plain text"
            | "preformatted text"
            | "texto préformatado" => Some(Kind::Code),
            _ => name
                .strip_prefix("heading ")
                .and_then(|n| n.parse().ok())
                .filter(|n| (1..=6).contains(n))
                .map(Kind::Heading),
        }
    }
}

/// Whether a character style, by its name, is for code. `Source_Text` is
/// pandoc's ODT name, kept by LibreOffice.
pub(crate) fn is_code_style(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "verbatim char"
            | "html code"
            | "html typewriter"
            | "source text"
            | "source_text"
            | "código-fonte"
    )
}

/// Paragraph kinds and code character styles by style id, from each style's
/// (English) name.
#[derive(Default)]
struct Styles {
    paragraphs: HashMap<String, Kind>,
    code_runs: Vec<String>,
    /// The alignment (`None` for justified) that a style sets, and the style it is
    /// based on.
    sides: HashMap<String, (Option<Option<Align>>, Option<String>)>,
}

impl Styles {
    /// The alignment a style gives its paragraphs.
    fn side(&self, style: &str) -> Option<Align> {
        let mut style = self.sides.get(style)?;
        for _ in 0..16 {
            match style {
                (Some(side), _) => return *side,
                (None, parent) => style = self.sides.get(parent.as_ref()?)?,
            }
        }
        None
    }
}

/// The alignment of a `w:jc`.
fn side(attrs: &str) -> Option<Align> {
    match attr(attrs, "w:val")?.as_ref() {
        "left" | "start" => Some(Align::Left),
        "center" => Some(Align::Center),
        "right" | "end" => Some(Align::Right),
        _ => None,
    }
}

fn styles(bytes: &[u8]) -> Result<Styles> {
    let mut tokens = Tokens::new(bytes)?;
    let (mut styles, mut current) = (Styles::default(), None);
    while let Some(token) = tokens.next_token()? {
        match token {
            Token::Start {
                name: "w:style",
                attrs,
                ..
            } => current = attr(attrs, "w:styleId").map(|id| id.into_owned()),
            Token::Start {
                name: "w:name",
                attrs,
                ..
            } => {
                let (Some(id), Some(name)) = (&current, attr(attrs, "w:val")) else {
                    continue;
                };
                if is_code_style(&name) {
                    styles.code_runs.push(id.clone());
                } else if let Some(kind) = Kind::of_style(&name) {
                    styles.paragraphs.insert(id.clone(), kind);
                }
            }
            Token::Start {
                name: name @ ("w:basedOn" | "w:jc"),
                attrs,
                ..
            } => {
                let Some(id) = &current else { continue };
                let style = styles.sides.entry(id.clone()).or_default();
                if name == "w:jc" {
                    style.0 = Some(side(attrs));
                } else {
                    style.1 = attr(attrs, "w:val").map(|parent| parent.into_owned());
                }
            }
            _ => {}
        }
    }
    Ok(styles)
}

/// Fonts a run is code in.
pub(crate) const MONOSPACE: [&str; 10] = [
    "consolas",
    "courier new",
    "courier",
    "menlo",
    "monaco",
    "lucida console",
    "cascadia mono",
    "cascadia code",
    "dejavu sans mono",
    "liberation mono",
];

/// List formats: numId → abstractNumId, and (abstractNumId, level) → (is
/// bullet, start).
#[derive(Default)]
struct Numbering {
    nums: HashMap<String, String>,
    levels: HashMap<(String, String), (bool, u64)>,
    /// A numbering's own first number for a level (`w:startOverride`).
    overrides: HashMap<(String, String), u64>,
}

impl Numbering {
    /// `None` for a bullet level, else the first number.
    fn start(&self, num: &str, level: &str) -> Option<u64> {
        let abstract_id = self.nums.get(num)?;
        let key = (num.to_owned(), level.to_owned());
        match self.levels.get(&(abstract_id.clone(), level.to_owned())) {
            Some(&(false, start)) => Some(self.overrides.get(&key).copied().unwrap_or(start)),
            _ => None,
        }
    }
}

fn numbering(bytes: &[u8]) -> Result<Numbering> {
    let mut tokens = Tokens::new(bytes)?;
    let mut numbering = Numbering::default();
    let (mut abstract_id, mut level, mut num) = (None::<String>, None::<String>, None::<String>);
    let mut override_level = None::<String>;
    let mut format = (false, 1u64);
    while let Some(token) = tokens.next_token()? {
        match token {
            Token::Start {
                name: "w:abstractNum",
                attrs,
                ..
            } => abstract_id = attr(attrs, "w:abstractNumId").map(|v| v.into_owned()),
            Token::Start {
                name: "w:lvl",
                attrs,
                ..
            } => {
                level = attr(attrs, "w:ilvl").map(|v| v.into_owned());
                format = (false, 1);
            }
            Token::Start {
                name: "w:numFmt",
                attrs,
                ..
            } if level.is_some() => {
                format.0 = attr(attrs, "w:val").is_some_and(|v| v == "bullet" || v == "none");
            }
            Token::Start {
                name: "w:start",
                attrs,
                ..
            } if level.is_some() => {
                format.1 = attr(attrs, "w:val")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(1);
            }
            Token::End("w:lvl") => {
                if let (Some(a), Some(l)) = (&abstract_id, level.take()) {
                    numbering.levels.insert((a.clone(), l), format);
                }
            }
            Token::Start {
                name: "w:num",
                attrs,
                ..
            } => num = attr(attrs, "w:numId").map(|v| v.into_owned()),
            Token::Start {
                name: "w:lvlOverride",
                attrs,
                ..
            } => override_level = attr(attrs, "w:ilvl").map(|v| v.into_owned()),
            Token::Start {
                name: "w:startOverride",
                attrs,
                ..
            } => {
                let start = attr(attrs, "w:val").and_then(|v| v.parse().ok());
                if let (Some(n), Some(l), Some(start)) = (&num, &override_level, start) {
                    numbering.overrides.insert((n.clone(), l.clone()), start);
                }
            }
            Token::Start {
                name: "w:abstractNumId",
                attrs,
                ..
            } => {
                if let (Some(n), Some(a)) = (&num, attr(attrs, "w:val")) {
                    numbering.nums.insert(n.clone(), a.into_owned());
                }
            }
            _ => {}
        }
    }
    Ok(numbering)
}

/// A hyperlink's target and tooltip.
pub(crate) type Link = (String, String);

/// A piece of paragraph text with its formatting.
pub(crate) enum Piece {
    Text {
        text: String,
        bold: bool,
        italic: bool,
        code: bool,
        link: Option<Link>,
    },
    Break {
        link: Option<Link>,
    },
    Picture {
        url: String,
        alt: String,
        link: Option<Link>,
        size: Size,
    },
}

pub(crate) fn image(url: String, alt: String, size: Size) -> Inline {
    let alt = match alt.is_empty() {
        true => Vec::new(),
        false => vec![Inline::Text(alt)],
    };
    Inline::Image {
        url,
        title: String::new(),
        alt,
        width: size.0,
        height: size.1,
    }
}

/// Whether there is a picture, which code cannot hold.
pub(crate) fn pictured(pieces: &[Piece]) -> bool {
    let picture = |piece: &Piece| matches!(piece, Piece::Picture { .. });
    pieces.iter().any(picture)
}

#[derive(Default)]
struct Paragraph {
    style: Option<String>,
    /// The alignment it sets itself; `None` for justified.
    side: Option<Option<Align>>,
    /// A bottom border or a VML horizontal rule: a thematic break if empty.
    rule: bool,
    num: Option<String>,
    level: Option<String>,
    pieces: Vec<Piece>,
}

/// An open list: its level, numbering id, first number and items.
type OpenList = (u32, String, Option<u64>, Vec<Vec<Block>>);

#[derive(Default)]
pub(crate) struct Builder {
    blocks: Vec<Block>,
    /// Open lists, outermost first.
    lists: Vec<OpenList>,
    /// Items so far per (numbering id, level): Word keeps counting a list
    /// across the paragraphs that interrupt it.
    counters: HashMap<(String, u32), u64>,
    /// The last block is a quote or code block the next paragraph of the
    /// same kind joins.
    joinable: Option<Kind>,
    max_depth: u32,
}

/// The outermost table being read, for DOCX, ODT, ODP, PPTX, RTF and DOC.
#[derive(Default)]
pub(crate) struct TableReader {
    /// Table nesting; only depth 1 makes rows and cells.
    pub(crate) depth: u32,
    header: bool,
    table: TableBuilder,
    pub(crate) cell: Cell,
    /// Cells that the file only counts, as those covered by merged ones, over all
    /// its tables: a small file can ask for many, so they count as nodes.
    counted: u64,
}

/// A cell being read: its paragraphs, a line break between them, and the alignment
/// they all have.
#[derive(Default)]
pub(crate) struct Cell {
    pub(crate) pieces: Vec<Piece>,
    align: Option<Align>,
}

impl Cell {
    pub(crate) fn paragraph(&mut self, pieces: Vec<Piece>, align: Option<Align>) {
        if pieces.is_empty() {
            return;
        }
        if self.pieces.is_empty() {
            self.align = align;
        } else {
            self.pieces.push(Piece::Break { link: None });
            self.align = self.align.filter(|before| Some(*before) == align);
        }
        self.pieces.extend(pieces);
    }
}

impl TableReader {
    pub(crate) fn start(&mut self) {
        self.depth += 1;
    }

    /// Marks the first row as a header, if no row has ended yet.
    pub(crate) fn header(&mut self) {
        if self.depth == 1 && self.table.is_empty() {
            self.header = true;
        }
    }

    /// A paragraph in the current cell, after a line break.
    pub(crate) fn paragraph(&mut self, pieces: Vec<Piece>, align: Option<Align>) {
        self.cell.paragraph(pieces, align);
    }

    pub(crate) fn end_cell(&mut self) {
        if self.depth == 1 {
            let Cell { pieces, align } = std::mem::take(&mut self.cell);
            self.table.cell(inlines(pieces), align);
        }
    }

    /// Ends a cell that the file says stands for `times`. The text of each copy counts
    /// too.
    pub(crate) fn end_cells(&mut self, times: usize, limits: &Limits) -> Result<()> {
        if self.depth != 1 {
            return Ok(());
        }
        let link = |link: &Option<Link>| {
            link.as_ref()
                .map_or(0, |(url, title)| url.len() + title.len())
        };
        let size = |piece: &Piece| match piece {
            Piece::Text { text, link: to, .. } => text.len() + link(to),
            Piece::Break { link: to } => link(to),
            Piece::Picture {
                url, alt, link: to, ..
            } => url.len() + alt.len() + link(to),
        };
        let Cell { pieces, align } = std::mem::take(&mut self.cell);
        let size = 1 + pieces.iter().map(size).sum::<usize>() as u64;
        let content = inlines(pieces);
        for _ in 1..times {
            self.counted = self.counted.saturating_add(size);
            limits.check_data_nodes(self.counted)?;
            self.table.cell(content.clone(), align);
        }
        self.table.cell(content, align);
        Ok(())
    }

    /// Adds `cells` that are none of their own, each noted by `note`: as covered,
    /// say. Text in the first, which no program shows, stays in its column.
    pub(crate) fn cover(
        &mut self,
        note: fn(&mut TableBuilder),
        cells: usize,
        limits: &Limits,
    ) -> Result<()> {
        if self.depth != 1 {
            return Ok(());
        }
        let text = cells > 0 && !self.cell.pieces.is_empty();
        if text {
            self.end_cell();
        }
        for _ in usize::from(text)..cells {
            self.counted += 1;
            limits.check_data_nodes(self.counted)?;
            note(&mut self.table);
        }
        Ok(())
    }

    pub(crate) fn end_row(&mut self) {
        if self.depth == 1 {
            self.table.end_row();
        }
    }

    /// The table once its outermost element ends; `None` without a cell.
    pub(crate) fn end(&mut self) -> Option<Block> {
        // A damaged file may end a table inside a row.
        self.end_row();
        self.depth = self.depth.saturating_sub(1);
        if self.depth > 0 {
            return None;
        }
        let header = std::mem::take(&mut self.header);
        self.table.end(header).map(Block::Table)
    }
}

impl Builder {
    pub(crate) fn block(&mut self, block: Block) {
        self.close_lists();
        self.joinable = None;
        self.blocks.push(block);
    }

    pub(crate) fn quote(&mut self, content: Vec<Inline>) {
        let paragraph = Block::Paragraph(content);
        if let (Some(Kind::Quote), Some(Block::Quote(blocks))) =
            (self.joinable, self.blocks.last_mut())
        {
            blocks.push(paragraph);
            return;
        }
        self.block(Block::Quote(vec![paragraph]));
        self.joinable = Some(Kind::Quote);
    }

    pub(crate) fn code(&mut self, line: String) {
        if let (Some(Kind::Code), Some(Block::Code { text, .. })) =
            (self.joinable, self.blocks.last_mut())
        {
            text.push('\n');
            text.push_str(&line);
            return;
        }
        if line.is_empty() {
            return;
        }
        self.block(Block::Code {
            info: String::new(),
            text: line,
        });
        self.joinable = Some(Kind::Code);
    }

    /// A paragraph of a word processor: what its style is for, whether it has a
    /// line below, and its level, numbering and first number in a list.
    pub(crate) fn styled(
        &mut self,
        kind: Option<Kind>,
        rule: bool,
        item: Option<(u32, &str, Option<u64>)>,
        pieces: Vec<Piece>,
    ) {
        if kind == Some(Kind::Code) && !pictured(&pieces) {
            self.code(code_line(pieces));
            return;
        }
        let content = inlines(pieces);
        if content.is_empty() && rule {
            self.block(Block::ThematicBreak);
            return;
        }
        match (kind, item) {
            (Some(Kind::Heading(level)), _) if !content.is_empty() => {
                self.block(Block::Heading { level, content });
            }
            (Some(Kind::Heading(_)), _) => {}
            (_, Some((level, num, start))) => self.list_item(level, num, start, content),
            _ if content.is_empty() => {}
            (Some(Kind::Quote), _) => self.quote(content),
            _ => self.block(Block::Paragraph(content)),
        }
    }

    /// As `styled`, for formats that repeat a style's look on its text, and
    /// with the outline level (from 0) of a paragraph with no such style.
    pub(crate) fn direct(
        &mut self,
        kind: Option<Kind>,
        outline: Option<u8>,
        rule: bool,
        item: Option<(u32, &str, Option<u64>)>,
        mut pieces: Vec<Piece>,
    ) {
        let outline = outline.filter(|&level| level < 6);
        let kind = kind.or(outline.map(|level| Kind::Heading(level + 1)));
        if matches!(kind, Some(Kind::Heading(_) | Kind::Quote)) {
            // No quote style is bold.
            drop_look(&mut pieces, kind != Some(Kind::Quote));
        }
        if kind.is_none() && item.is_none() && !(rule && pieces.is_empty()) {
            self.text(pieces);
        } else {
            self.styled(kind, rule, item, pieces);
        }
    }

    /// A paragraph with no style to say what it is: code when all of it is.
    pub(crate) fn text(&mut self, pieces: Vec<Piece>) {
        let code = |piece: &Piece| match piece {
            Piece::Text { text, code, .. } => *code || text.trim().is_empty(),
            Piece::Break { .. } => true,
            Piece::Picture { .. } => false,
        };
        let any = |piece: &Piece| matches!(piece, Piece::Text { code: true, .. });
        if pieces.iter().all(code) && pieces.iter().any(any) {
            self.code(code_line(pieces));
            return;
        }
        let content = inlines(pieces);
        if !content.is_empty() {
            self.block(Block::Paragraph(content));
        }
    }

    pub(crate) fn list_item(
        &mut self,
        level: u32,
        num: &str,
        start: Option<u64>,
        content: Vec<Inline>,
    ) {
        self.joinable = None;
        while self.lists.last().is_some_and(|(l, ..)| *l > level) {
            self.close_one();
        }
        // Another numbering at the same level is another list.
        if self
            .lists
            .last()
            .is_some_and(|(l, n, ..)| *l == level && n != num)
        {
            self.close_one();
        }
        let counted = self.counters.entry((num.to_owned(), level)).or_insert(0);
        let before = *counted;
        *counted += 1;
        self.counters.retain(|(n, l), _| n != num || *l <= level);
        if self.lists.last().is_none_or(|(l, ..)| *l < level) {
            let start = start.map(|start| start + before);
            self.lists.push((level, num.to_owned(), start, Vec::new()));
            self.max_depth = self.max_depth.max(self.lists.len() as u32 * 2);
        }
        let item = if content.is_empty() {
            Vec::new()
        } else {
            vec![Block::Paragraph(content)]
        };
        self.lists.last_mut().expect("just pushed").3.push(item);
    }

    fn close_one(&mut self) {
        let (_, _, start, items) = self.lists.pop().expect("an open list");
        let list = Block::List {
            start,
            tight: true,
            items,
        };
        match self.lists.last_mut() {
            Some((.., parent)) => match parent.last_mut() {
                Some(item) => item.push(list),
                None => parent.push(vec![list]),
            },
            None => self.blocks.push(list),
        }
    }

    /// A later paragraph of the current list item; a plain paragraph if no
    /// list is open.
    pub(crate) fn item_paragraph(&mut self, content: Vec<Inline>) {
        match self.lists.last_mut().and_then(|list| list.3.last_mut()) {
            Some(item) => item.push(Block::Paragraph(content)),
            None => self.block(Block::Paragraph(content)),
        }
    }

    /// The blocks, once open lists close; core's `check_data_depth` on list
    /// nesting.
    pub(crate) fn finish(mut self, limits: &Limits) -> Result<Vec<Block>> {
        self.close_lists();
        limits.check_data_depth(self.max_depth + 1)?;
        Ok(self.blocks)
    }

    pub(crate) fn close_lists(&mut self) {
        while !self.lists.is_empty() {
            self.close_one();
        }
    }
}

/// The size in the `style` of a VML shape.
fn shape_size(style: &str) -> Size {
    let side = |name: &str| {
        let mut rules = style.split(';').filter_map(|rule| rule.split_once(':'));
        let (_, length) = rules.find(|(rule, _)| rule.trim() == name)?;
        pixels(length)
    };
    (side("width"), side("height"))
}

/// Elements whose content is not body text.
const SKIP: [&str; 12] = [
    "w:instrText",
    "w:delText",
    "w:drawing",
    "w:pict",
    "w:object",
    "mc:AlternateContent",
    "w:footnoteReference",
    "w:commentReference",
    "w:rPrChange",
    "w:pPrChange",
    "w:tcPrChange",
    "w:trPrChange",
];

fn walk(
    bytes: &[u8],
    rels: &Relationships,
    package: &mut Package<'_>,
    styles: &Styles,
    numbering: &Numbering,
    out: &mut Builder,
) -> Result<()> {
    let mut tokens = Tokens::new(bytes)?;
    let mut paragraph: Option<Paragraph> = None;
    let (mut bold, mut italic, mut code) = (false, false, false);
    let (mut in_run_props, mut in_text, mut in_borders) = (false, false, false);
    let mut link: Option<Link> = None;
    let mut skip_depth = 0u32;
    // In what stands in for a drawing in older programs; and the description of a
    // drawing, and the link that it is itself.
    let (mut fallback, mut alt, mut own_link) = (false, String::new(), None);
    // How large it is, whether it is of several, and whether its picture is the last
    // piece of the paragraph.
    let (mut size, mut group, mut placed) = (Size::default(), false, false);
    let mut table = TableReader::default();
    // Columns the current cell of the outer table is wide, and whether it goes on
    // from the row above.
    let (mut span, mut below) = (1usize, false);
    while let Some(token) = tokens.next_token()? {
        if skip_depth > 0 {
            match token {
                Token::Start {
                    name,
                    self_closing: false,
                    ..
                } if SKIP.contains(&name) => skip_depth += 1,
                Token::End(name) if SKIP.contains(&name) => skip_depth -= 1,
                Token::Start {
                    name: "mc:Fallback",
                    self_closing,
                    ..
                } => fallback = !self_closing,
                Token::End("mc:Fallback") => fallback = false,
                Token::Start {
                    name: "wp:extent",
                    attrs,
                    ..
                } => size = extent(attrs),
                // The size is that of all the shapes in it.
                Token::Start {
                    name: "wpg:wgp" | "wpc:wpc" | "v:group",
                    self_closing,
                    ..
                } => group = !self_closing,
                Token::End("wpg:wgp" | "wpc:wpc" | "v:group") => group = false,
                Token::Start {
                    name: name @ ("wp:docPr" | "v:shape"),
                    attrs,
                    ..
                } => {
                    let key = if name == "v:shape" { "alt" } else { "descr" };
                    alt = attr(attrs, key).unwrap_or_default().into_owned();
                    own_link = None;
                    if name == "v:shape" {
                        size = shape_size(&attr(attrs, "style").unwrap_or_default());
                    }
                }
                Token::Start {
                    name: "a:hlinkClick",
                    attrs,
                    ..
                } => own_link = linked(attrs, "tooltip", rels),
                Token::Start {
                    name: "a:srcRect",
                    attrs,
                    ..
                } if placed && cropped(attrs, ["l", "t", "r", "b"]) => {
                    let pieces = paragraph.as_mut().map(|p| p.pieces.last_mut());
                    if let Some(Some(Piece::Picture { size, .. })) = pieces {
                        *size = Size::default();
                    }
                }
                Token::Start {
                    name: "a:blip" | "v:imagedata",
                    attrs,
                    ..
                } if !fallback => {
                    let id = ["r:embed", "r:id", "r:link"];
                    let id = id.iter().find_map(|name| attr(attrs, name));
                    let sides = ["cropleft", "croptop", "cropright", "cropbottom"];
                    let said = match group || cropped(attrs, sides) {
                        true => Size::default(),
                        false => size,
                    };
                    let picture = package.related_picture(&id.unwrap_or_default(), rels, said)?;
                    placed = false;
                    if let (Some(p), Some((url, size))) = (&mut paragraph, picture) {
                        p.pieces.push(Piece::Picture {
                            url,
                            alt: alt.clone(),
                            link: own_link.clone().or_else(|| link.clone()),
                            size,
                        });
                        placed = true;
                    }
                }
                Token::Start {
                    name: "v:rect",
                    attrs,
                    ..
                } => {
                    if let (Some(p), Some("t")) = (&mut paragraph, attr(attrs, "o:hr").as_deref()) {
                        p.rule = true;
                    }
                }
                _ => {}
            }
            continue;
        }
        match token {
            Token::Start {
                name,
                self_closing: false,
                ..
            } if SKIP.contains(&name) => skip_depth = 1,
            Token::Start {
                name: "w:tbl",
                self_closing: false,
                ..
            } => table.start(),
            Token::End("w:tbl") => {
                if let Some(block) = table.end() {
                    out.block(block);
                }
            }
            Token::Start {
                name: "w:gridSpan",
                attrs,
                ..
            } if table.depth == 1 => {
                let columns = attr(attrs, "w:val").and_then(|v| v.parse().ok());
                span = columns.unwrap_or(1).min(1000);
            }
            Token::Start {
                name: "w:vMerge",
                attrs,
                ..
            } if table.depth == 1 => {
                below = attr(attrs, "w:val").is_none_or(|v| v == "continue");
            }
            Token::Start {
                name: "w:gridBefore",
                attrs,
                ..
            } => {
                let columns = attr(attrs, "w:val").and_then(|v| v.parse().ok());
                let columns = columns.unwrap_or(0usize).min(1000);
                table.cover(TableBuilder::gap, columns, package.limits)?;
            }
            Token::End("w:tc") if table.depth == 1 => {
                if below {
                    table.cover(TableBuilder::below, 1, package.limits)?;
                } else {
                    table.end_cell();
                }
                let covered = span.saturating_sub(1);
                table.cover(TableBuilder::covered, covered, package.limits)?;
                (span, below) = (1, false);
            }
            Token::End("w:tr") => table.end_row(),
            Token::Start {
                name: "w:tblHeader",
                attrs,
                ..
            } => {
                if attr(attrs, "w:val").is_none_or(|v| !matches!(v.as_ref(), "0" | "false" | "off"))
                {
                    table.header();
                }
            }
            Token::Start {
                name: "w:tblLook",
                attrs,
                ..
            } => {
                // `w:firstRow`, or bit 0x20 of the older hex `w:val`.
                let first_row = match attr(attrs, "w:firstRow") {
                    Some(v) => matches!(v.as_ref(), "1" | "true" | "on"),
                    None => attr(attrs, "w:val")
                        .and_then(|v| u16::from_str_radix(&v, 16).ok())
                        .is_some_and(|v| v & 0x20 != 0),
                };
                if first_row {
                    table.header();
                }
            }
            Token::Start {
                name: "w:p",
                self_closing,
                ..
            } => {
                paragraph = (!self_closing).then(Paragraph::default);
            }
            Token::End("w:p") => {
                let Some(p) = paragraph.take() else { continue };
                if table.depth > 0 {
                    let style = || p.style.as_deref().and_then(|style| styles.side(style));
                    table.paragraph(p.pieces, p.side.unwrap_or_else(style));
                    continue;
                }
                let kind = p
                    .style
                    .as_ref()
                    .and_then(|s| styles.paragraphs.get(s))
                    .copied();
                let item = p.num.as_deref().filter(|num| *num != "0").map(|num| {
                    let level = p.level.as_deref().unwrap_or("0");
                    let start = numbering.start(num, level);
                    (level.parse().unwrap_or(0), num, start)
                });
                out.styled(kind, p.rule, item, p.pieces);
            }
            Token::Start {
                name: "w:pStyle",
                attrs,
                ..
            } => {
                if let Some(p) = &mut paragraph {
                    p.style = attr(attrs, "w:val").map(|v| v.into_owned());
                }
            }
            Token::Start {
                name: "w:jc",
                attrs,
                ..
            } => {
                if let Some(p) = &mut paragraph {
                    p.side = Some(side(attrs));
                }
            }
            Token::Start {
                name: "w:numId",
                attrs,
                ..
            } => {
                if let Some(p) = &mut paragraph {
                    p.num = attr(attrs, "w:val").map(|v| v.into_owned());
                }
            }
            Token::Start {
                name: "w:ilvl",
                attrs,
                ..
            } => {
                if let Some(p) = &mut paragraph {
                    p.level = attr(attrs, "w:val").map(|v| v.into_owned());
                }
            }
            Token::Start {
                name: "w:hyperlink",
                attrs,
                self_closing: false,
            } => link = linked(attrs, "w:tooltip", rels),
            Token::End("w:hyperlink") => link = None,
            Token::Start { name: "w:r", .. } => (bold, italic, code) = (false, false, false),
            Token::Start {
                name: "w:rStyle",
                attrs,
                ..
            } if in_run_props => {
                code |= attr(attrs, "w:val")
                    .is_some_and(|id| styles.code_runs.iter().any(|c| *c == id));
            }
            Token::Start {
                name: "w:rFonts",
                attrs,
                ..
            } if in_run_props => {
                let font = attr(attrs, "w:ascii").map(|f| f.to_ascii_lowercase());
                code |= font.is_some_and(|f| MONOSPACE.contains(&f.as_str()));
            }
            Token::Start {
                name: "w:pBdr",
                self_closing: false,
                ..
            } => in_borders = true,
            Token::End("w:pBdr") => in_borders = false,
            Token::Start {
                name: "w:bottom",
                attrs,
                ..
            } if in_borders => {
                if let Some(p) = &mut paragraph {
                    p.rule |= attr(attrs, "w:val").is_some_and(|v| v != "none" && v != "nil");
                }
            }
            Token::Start {
                name: "w:rPr",
                self_closing: false,
                ..
            } => in_run_props = true,
            Token::End("w:rPr") => in_run_props = false,
            Token::Start {
                name: name @ ("w:b" | "w:i"),
                attrs,
                ..
            } if in_run_props => {
                let on = attr(attrs, "w:val")
                    .is_none_or(|v| !matches!(v.as_ref(), "0" | "false" | "off"));
                if name == "w:b" {
                    bold = on;
                } else {
                    italic = on;
                }
            }
            Token::Start {
                name: "w:t",
                self_closing: false,
                ..
            } => in_text = true,
            Token::End("w:t") => in_text = false,
            Token::Text(text) if in_text => {
                if let Some(p) = &mut paragraph {
                    p.pieces.push(Piece::Text {
                        text: text.into_owned(),
                        bold,
                        italic,
                        code,
                        link: link.clone(),
                    });
                }
            }
            Token::Start { name: "w:tab", .. } if !in_run_props => {
                if let Some(p) = &mut paragraph {
                    p.pieces.push(Piece::Text {
                        text: "\t".into(),
                        bold,
                        italic,
                        code,
                        link: link.clone(),
                    });
                }
            }
            Token::Start {
                name: "w:br" | "w:cr",
                attrs,
                ..
            } => {
                // Page and column breaks are layout, not line breaks.
                let layout = attr(attrs, "w:type").is_some_and(|t| t != "textWrapping");
                if let (Some(p), false) = (&mut paragraph, layout) {
                    p.pieces.push(Piece::Break { link: link.clone() });
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Where the relationship of a link's `r:id` leads, and its `tooltip`.
pub(crate) fn linked(attrs: &str, tooltip: &str, rels: &Relationships) -> Option<Link> {
    let id = attr(attrs, "r:id")?;
    let part = rels.get(id.as_ref()).filter(|part| part.external)?;
    let tooltip = attr(attrs, tooltip).unwrap_or_default().into_owned();
    Some((part.target.clone(), tooltip))
}

/// Pieces into inlines: adjacent pieces with the same formatting merge, bold
/// wraps italic, a link wraps its pieces; trailing breaks and spaces go.
pub(crate) fn inlines(pieces: Vec<Piece>) -> Vec<Inline> {
    let mut out: Vec<(Option<Link>, Vec<Inline>)> = Vec::new();
    let mut last_format = None;
    for piece in pieces {
        let (link, inline, format) = match piece {
            Piece::Text {
                text,
                bold,
                italic,
                code,
                link,
            } => {
                let format = (bold, italic, code);
                (link, Inline::Text(text), Some(format))
            }
            Piece::Break { link } => (link, Inline::HardBreak, None),
            Piece::Picture {
                url,
                alt,
                link,
                size,
            } => (link, image(url, alt, size), None),
        };
        if out.last().is_none_or(|(l, _)| *l != link) {
            out.push((link, Vec::new()));
            last_format = None;
        }
        let group = &mut out.last_mut().expect("just pushed").1;
        match (inline, format) {
            (Inline::Text(text), Some(format)) if last_format == Some(format) => {
                if let Some(target) = innermost_text(group.last_mut().expect("same format before"))
                {
                    target.push_str(&text);
                }
            }
            (Inline::Text(text), Some(format @ (_, _, true))) => {
                group.push(Inline::Code(text));
                last_format = Some(format);
            }
            (Inline::Text(text), Some((bold, italic, false))) => {
                let mut inline = Inline::Text(text);
                if italic {
                    inline = Inline::Emphasis(vec![inline]);
                }
                if bold {
                    inline = Inline::Strong(vec![inline]);
                }
                group.push(inline);
                last_format = Some((bold, italic, false));
            }
            (inline, _) => {
                group.push(inline);
                last_format = None;
            }
        }
    }
    let mut inlines: Vec<Inline> = out
        .into_iter()
        .flat_map(|(link, content)| match link {
            Some((url, title)) => vec![Inline::Link {
                url,
                title,
                content,
            }],
            None => content,
        })
        .collect();
    while matches!(inlines.last(), Some(Inline::HardBreak)) {
        inlines.pop();
    }
    // Indenting tabs and trailing spaces are layout; a run left empty goes.
    while let Some(first) = inlines.first_mut().and_then(innermost_text) {
        *first = first.trim_start().to_owned();
        if !first.is_empty() {
            break;
        }
        inlines.remove(0);
    }
    while let Some(last) = inlines.last_mut().and_then(innermost_text) {
        *last = last.trim_end().to_owned();
        if !last.is_empty() {
            break;
        }
        inlines.pop();
    }
    if inlines
        .iter()
        .all(|inline| matches!(inline, Inline::Text(t) if t.trim().is_empty()))
    {
        inlines.clear();
    }
    inlines
}

/// A code paragraph's text, breaks as newlines, nothing trimmed.
pub(crate) fn code_line(pieces: Vec<Piece>) -> String {
    let mut line = String::new();
    for piece in pieces {
        match piece {
            Piece::Text { text, .. } => line.push_str(&text),
            Piece::Break { .. } => line.push('\n'),
            Piece::Picture { .. } => {}
        }
    }
    line
}

/// Drops italic, and bold if `bold`, that all of a heading or quote has: formats
/// that write a style's look on its text repeat it there, and it is no emphasis.
pub(crate) fn drop_look(pieces: &mut [Piece], bold: bool) {
    let all = |of: fn(&Piece) -> bool| pieces.iter().all(of);
    let all_bold = bold && all(|piece| !matches!(piece, Piece::Text { bold: false, .. }));
    let all_italic = all(|piece| !matches!(piece, Piece::Text { italic: false, .. }));
    for piece in pieces {
        if let Piece::Text { bold, italic, .. } = piece {
            *bold &= !all_bold;
            *italic &= !all_italic;
        }
    }
}

/// The text inside a run's `Text`, `Code`, `Emphasis(Text)` or `Strong(..)`
/// wrapper.
fn innermost_text(inline: &mut Inline) -> Option<&mut String> {
    match inline {
        Inline::Text(text) | Inline::Code(text) => Some(text),
        Inline::Emphasis(inner) | Inline::Strong(inner) => innermost_text(inner.last_mut()?),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use primateria_core::{Span, Table};

    use super::*;

    /// `walk` over a body, with a `max_data_nodes` of `nodes`.
    fn read(body: &str, nodes: u64) -> Result<Vec<Block>> {
        read_styled(body, nodes, &Styles::default())
    }

    fn read_styled(body: &str, nodes: u64, styles: &Styles) -> Result<Vec<Block>> {
        let xml = format!("<w:document><w:body>{body}</w:body></w:document>");
        let empty = crate::zip::write::<&str>(&[]).unwrap();
        let limits = Limits {
            max_data_nodes: nodes,
            ..Limits::default()
        };
        let mut package = Package::open(&empty, &limits).unwrap();
        let mut out = Builder::default();
        walk(
            xml.as_bytes(),
            &Relationships::default(),
            &mut package,
            styles,
            &Numbering::default(),
            &mut out,
        )?;
        out.finish(&limits)
    }

    /// The text of the cells of each table.
    fn tables(body: &str) -> Vec<Vec<Vec<String>>> {
        let text = |cell: &Vec<Inline>| match cell.as_slice() {
            [] => String::new(),
            [Inline::Text(text)] => text.clone(),
            other => panic!("{other:?}"),
        };
        read(body, u64::MAX)
            .unwrap()
            .iter()
            .map(|block| match block {
                Block::Table(Table { rows, .. }) => rows
                    .iter()
                    .map(|row| row.iter().map(text).collect())
                    .collect(),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    fn table(rows: &[&str]) -> String {
        let rows: String = rows.iter().map(|r| format!("<w:tr>{r}</w:tr>")).collect();
        format!("<w:tbl>{rows}</w:tbl>")
    }

    fn cell(text: &str) -> String {
        format!("<w:tc><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>")
    }

    /// A cell `span` columns wide.
    fn wide(span: u32, content: &str) -> String {
        format!(
            r#"<w:tc><w:tcPr><w:gridSpan w:val="{span}"/></w:tcPr><w:p><w:r><w:t>{content}</w:t></w:r></w:p></w:tc>"#
        )
    }

    /// A cell with these properties.
    fn with(props: &str, text: &str) -> String {
        format!("<w:tc><w:tcPr>{props}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>")
    }

    /// Row, column, rows and columns of each merged cell of the table `body` is.
    fn merged(body: &str) -> Vec<[usize; 4]> {
        match read(body, u64::MAX).unwrap().as_slice() {
            [Block::Table(table)] => table
                .spans
                .iter()
                .map(
                    |&Span {
                         row,
                         column,
                         rows,
                         columns,
                     }| [row, column, rows, columns],
                )
                .collect(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn cells_merge_both_ways() {
        let start = r#"<w:gridSpan w:val="2"/><w:vMerge w:val="restart"/>"#;
        let rows = |goes_on: &str| {
            table(&[
                &(cell("1") + &cell("2") + &cell("3")),
                &(with(start, "a") + &cell("b")),
                &(with(goes_on, "") + &cell("c")),
                &(with(start, "d") + &cell("e")),
            ])
        };
        let read = [
            ["1", "2", "3"],
            ["a", "", "b"],
            ["", "", "c"],
            ["d", "", "e"],
        ];
        for goes_on in ["<w:vMerge/>", r#"<w:vMerge w:val="continue"/>"#] {
            let body = rows(&format!(r#"<w:gridSpan w:val="2"/>{goes_on}"#));
            assert_eq!(tables(&body), [read]);
            assert_eq!(merged(&body), [[1, 0, 2, 2], [3, 0, 1, 2]]);
        }
        // The text in a covered cell is not lost.
        let hidden = table(&[
            &with(start, "a"),
            &with("<w:vMerge/>", "t"),
            &cell("z").repeat(2),
        ]);
        assert_eq!(
            tables(&hidden),
            [[vec!["a", ""], vec!["t"], vec!["z", "z"]]]
        );
        assert_eq!(merged(&hidden), [[0, 0, 1, 2]]);
        // A merge inside a cell is not that of the cell.
        let inner = table(&[&with("<w:vMerge/>", "in")]);
        let nested = table(&[&cell("x"), &format!("<w:tc>{inner}</w:tc>")]);
        assert_eq!(merged(&nested), [[0; 4]; 0]);
    }

    #[test]
    fn a_row_that_starts_late_keeps_its_columns() {
        let late = |props: &str| format!("<w:trPr>{props}</w:trPr>{}", cell("c"));
        let rows = |props: &str| {
            let first = cell("a") + &cell("b") + &cell("c");
            tables(&table(&[&first, &late(props)])).remove(0)
        };
        let two = r#"<w:gridBefore w:val="2"/>"#;
        assert_eq!(rows(two)[1], ["", "", "c"]);
        // Before a tracked change, and with no more columns than a cell may cover.
        let before = format!("{two}<w:trPrChange><w:trPr>{two}</w:trPr></w:trPrChange>");
        assert_eq!(rows(&before)[1], ["", "", "c"]);
        assert_eq!(rows(&two.replace('2', "99999"))[1], ["", "", "c"]);
        // A row that ends early has fewer cells.
        assert_eq!(rows(r#"<w:gridAfter w:val="2"/>"#)[1], ["c"]);
    }

    #[test]
    fn columns_keep_their_alignment() {
        let styles = styles(
            br#"<w:styles><w:style w:styleId="Base"><w:pPr><w:jc w:val="center"/></w:pPr></w:style>
            <w:style w:styleId="Child"><w:basedOn w:val="Base"/></w:style>
            <w:style w:styleId="Loop"><w:basedOn w:val="Loop"/></w:style></w:styles>"#,
        )
        .unwrap();
        let cell = |props: &str| {
            format!("<w:tc><w:p><w:pPr>{props}</w:pPr><w:r><w:t>x</w:t></w:r></w:p></w:tc>")
        };
        let align = |cells: &[&str]| {
            let cells: String = cells.iter().map(|props| cell(props)).collect();
            // The row's own is where the table goes on the page.
            let row = format!(r#"<w:trPr><w:jc w:val="right"/></w:trPr>{cells}"#);
            match read_styled(&table(&[&row]), 100, &styles)
                .unwrap()
                .as_slice()
            {
                [Block::Table(table)] => table.align.clone(),
                other => panic!("{other:?}"),
            }
        };
        let (left, right) = (r#"<w:jc w:val="start"/>"#, r#"<w:jc w:val="right"/>"#);
        let (base, child) = (
            r#"<w:pStyle w:val="Base"/>"#,
            r#"<w:pStyle w:val="Child"/>"#,
        );
        let (l, c, r) = (Some(Align::Left), Some(Align::Center), Some(Align::Right));
        assert_eq!(align(&[left, right, base, child]), [l, r, c, c]);
        // Justified, over a style, is none; and what a tracked change replaced is not it.
        let both = format!(r#"{child}<w:jc w:val="both"/>"#);
        let changed = format!("{right}<w:pPrChange><w:pPr>{left}</w:pPr></w:pPrChange>");
        assert_eq!(
            align(&[&both, r#"<w:pStyle w:val="Loop"/>"#, &changed]),
            [None, None, r]
        );
    }

    #[test]
    fn a_table_inside_a_cell_moves_no_column() {
        // [ [x, 3 wide] | y ] over [ p | q ]
        let inner = table(&[&wide(3, "x")]);
        let top = format!("<w:tc>{inner}</w:tc>{}", cell("y"));
        let bottom = cell("p") + &cell("q");
        assert_eq!(tables(&table(&[&top, &bottom])), [[["x", "y"], ["p", "q"]]]);
        // A merged cell keeps its width past the table inside it.
        let outer = format!(
            r#"<w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr>{inner}</w:tc>{}"#,
            cell("y")
        );
        let read = &tables(&table(&[&outer, &cell("z").repeat(9)]))[0];
        assert_eq!(read[0], ["x", "", "y"]);
    }

    #[test]
    fn columns_that_no_row_keeps_apart_are_one() {
        // The border between two columns is a little off in the first row.
        assert_eq!(
            tables(&table(&[
                &(cell("Item") + &wide(2, "Value")),
                &(wide(2, "Bolt") + &cell("4")),
                &(wide(2, "Nut") + &cell("9")),
            ])),
            [[["Item", "Value"], ["Bolt", "4"], ["Nut", "9"]]]
        );
        // `C` is not under `D`, which the second row still has.
        let below = "<w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>";
        assert_eq!(
            tables(&table(&[
                &(wide(2, "x") + &cell("D")),
                &(cell("w") + &cell("C") + below),
            ])),
            [[["x", "", "D"], ["w", "C", ""]]]
        );
    }

    #[test]
    fn covered_cells_count_as_nodes() {
        // Two tables of 59 covered cells each, and a limit of 100.
        let one = table(&[&(wide(60, "a") + &cell("b"))]);
        assert!(read(&one, 100).is_ok());
        assert!(matches!(
            read(&one.repeat(2), 100),
            Err(Error::LimitExceeded("data nodes"))
        ));
    }

    #[test]
    fn a_cell_wider_than_the_table_adds_no_column() {
        let top = wide(100, "t");
        let bottom = cell("a") + &cell("b") + &cell("c");
        assert_eq!(
            tables(&table(&[&top, &bottom])),
            [[["t", "", ""], ["a", "b", "c"]]]
        );
        // The columns of a table are not those of the one before it.
        let two = table(&[&(cell("a") + &cell("b") + &cell("c"))]);
        let one = table(&[&wide(3, "t")]);
        assert_eq!(tables(&(two + &one))[1], [["t"]]);
    }

    #[test]
    fn a_row_without_an_end_stays_in_its_table() {
        let cut = format!("<w:tbl><w:tr>{}{}</w:tbl>", cell("12"), cell("5"));
        let next = table(&[&cell("c")]);
        assert_eq!(tables(&(cut + &next)), [[vec!["12", "5"]], [vec!["c"]]]);
    }

    #[test]
    fn odd_widths() {
        // The second row keeps more columns apart than any first one may have.
        let apart = cell("z").repeat(6000);
        let columns = |first: String| tables(&table(&[&(first + &cell("z")), &apart]))[0][0].len();
        assert_eq!(columns(wide(0, "a")), 2);
        assert_eq!(columns(wide(5000, "a")), 1001);
        assert_eq!(
            columns("<w:tc><w:tcPr><w:gridSpan/></w:tcPr></w:tc>".into()),
            2
        );
        // The width before a tracked change is not the cell's.
        let changed = r#"<w:tc><w:tcPr><w:gridSpan w:val="2"/><w:tcPrChange><w:tcPr><w:gridSpan w:val="4"/></w:tcPr></w:tcPrChange></w:tcPr></w:tc>"#;
        assert_eq!(columns(changed.into()), 3);
    }

    #[test]
    fn a_covered_cell_with_text_keeps_it() {
        let limits = Limits::default();
        let mut reader = TableReader::default();
        reader.start();
        reader.paragraph(vec![text("hidden")], None);
        reader.cover(TableBuilder::covered, 2, &limits).unwrap();
        reader.end_row();
        // Inside a nested table nothing is covered.
        reader.start();
        reader.cover(TableBuilder::covered, 1, &limits).unwrap();
        reader.end();
        let rows = vec![vec![vec![Inline::Text("hidden".into())]]];
        assert_eq!(reader.counted, 1);
        assert_eq!(reader.end(), Some(Block::Table(Table::new(false, rows))));
    }

    fn text(text: &str) -> Piece {
        Piece::Text {
            text: text.into(),
            bold: false,
            italic: false,
            code: false,
            link: None,
        }
    }
}
