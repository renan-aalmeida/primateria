//! PPTX presentations (ECMA-376 PresentationML) into the document IR.

use std::collections::HashMap;
use std::rc::Rc;

use primateria_core::{
    Block, DecodeContext, Decoder, Document, Error, Inline, Limits, Object, Result,
};

use crate::docx::{drop_look, inlines, Builder, Link, Piece, TableReader, MONOSPACE};
use crate::xml::{attr, Token, Tokens};
use crate::zip::Archive;

/// Decodes the text of the slides, in order, hidden ones too: a slide's title
/// is a level 1 heading (a slide without one starts after a thematic break),
/// its bulleted and numbered paragraphs are lists, nested by their level, as
/// the slide, its layout and its master say; other text is paragraphs, and code
/// where all of it is in a monospace font. Bold, italic and code text,
/// hyperlinks to external targets and line breaks are kept. The first row of a
/// table is a header when the table's look says so. Text comes in the order of
/// the slide's shapes, which is what a screen reader says. Left out: speaker
/// notes, slide numbers, dates and footers, charts, SmartArt, and pictures.
///
/// Errors: `Corrupt("office: ...")`/`Corrupt("zip: ...")` for a damaged
/// package.
#[derive(Debug, Default, Clone, Copy)]
pub struct PptxDecoder;

const MAIN: &str = "ppt/presentation.xml";

impl Decoder for PptxDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let mut package = Package {
            archive: Archive::open(input)?,
            limits,
            read: 0,
        };
        let main = package
            .part(MAIN)?
            .ok_or(Error::Corrupt("pptx: no ppt/presentation.xml"))?;
        let parts = package.relationships(MAIN)?;
        let mut sheets: HashMap<String, Rc<Sheet>> = HashMap::new();
        let mut blocks = Vec::new();
        for id in slide_ids(&main)? {
            let Some(path) = parts.get(&id).map(|part| &part.target) else {
                continue;
            };
            let Some(slide) = package.part(path)? else {
                continue;
            };
            let rels = package.relationships(path)?;
            let layout = package.sheet_of(&rels, "/slideLayout", &mut sheets)?;
            let (title, content) = walk(&slide, &rels, &layout)?;
            add_slide(title, content.finish(limits)?, &mut blocks);
        }
        Ok(Object::Document(Document { blocks }))
    }
}

/// Adds a slide's title as a heading, then its content. A slide without a title
/// is told from the one before by a thematic break.
pub(crate) fn add_slide(mut title: Vec<Piece>, content: Vec<Block>, out: &mut Vec<Block>) {
    drop_look(&mut title, true);
    let title = inlines(title);
    if !title.is_empty() {
        out.push(Block::Heading {
            level: 1,
            content: title,
        });
    } else if !out.is_empty() && !content.is_empty() {
        out.push(Block::ThematicBreak);
    }
    out.extend(content);
}

/// The open lists of a slide. A list goes on while its paragraphs do, whatever
/// the file calls each, and the next one counts from its own start.
#[derive(Default)]
pub(crate) struct Lists {
    /// Level, whether numbered, and id of each open list, outermost first.
    open: Vec<(u32, bool, u32)>,
    made: u32,
}

impl Lists {
    pub(crate) fn item(
        &mut self,
        level: u32,
        start: Option<u64>,
        content: Vec<Inline>,
        out: &mut Builder,
    ) {
        self.open.retain(|&(open, ..)| open <= level);
        let numbered = start.is_some();
        match self.open.last_mut() {
            Some((open, kind, _)) if *open == level && *kind == numbered => {}
            last => {
                self.made += 1;
                let list = (level, numbered, self.made);
                match last {
                    Some(other) if other.0 == level => *other = list,
                    _ => self.open.push(list),
                }
            }
        }
        let id = self.open.last().expect("just pushed").2;
        out.list_item(level, &id.to_string(), start, content);
    }

    /// The lists end: before other text, and with the shape.
    pub(crate) fn end(&mut self, out: &mut Builder) {
        if !self.open.is_empty() {
            self.open.clear();
            out.close_lists();
        }
    }
}

struct Relationship {
    kind: String,
    /// The path in the package, or the address when `external`.
    target: String,
    external: bool,
}

type Relationships = HashMap<String, Relationship>;

struct Package<'a> {
    archive: Archive<'a>,
    limits: &'a Limits,
    /// Bytes of parts so far: a small file can name one large part many times.
    read: usize,
}

impl Package<'_> {
    fn part(&mut self, path: &str) -> Result<Option<Vec<u8>>> {
        let part = self.archive.read(path, self.limits)?;
        self.read += part.as_ref().map_or(0, Vec::len);
        self.limits.check_input_len(self.read)?;
        Ok(part)
    }

    /// What the part at `path` refers to, by id.
    fn relationships(&mut self, path: &str) -> Result<Relationships> {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let mut rels = HashMap::new();
        let Some(bytes) = self.part(&format!("{folder}/_rels/{name}.rels"))? else {
            return Ok(rels);
        };
        let mut tokens = Tokens::new(&bytes)?;
        while let Some(token) = tokens.next_token()? {
            let Token::Start {
                name: "Relationship",
                attrs,
                ..
            } = token
            else {
                continue;
            };
            let value = |name: &str| attr(attrs, name).map(|value| value.into_owned());
            if let (Some(id), Some(kind), Some(target)) =
                (value("Id"), value("Type"), value("Target"))
            {
                let external = value("TargetMode").is_some_and(|mode| mode == "External");
                let target = match external {
                    true => target,
                    false => resolve(folder, &target),
                };
                rels.insert(
                    id,
                    Relationship {
                        kind,
                        target,
                        external,
                    },
                );
            }
        }
        Ok(rels)
    }

    /// The layout of a slide, or the master of a layout, with its own master's
    /// bullets below its own.
    fn sheet_of(
        &mut self,
        rels: &Relationships,
        kind: &str,
        sheets: &mut HashMap<String, Rc<Sheet>>,
    ) -> Result<Rc<Sheet>> {
        let Some(part) = rels.values().find(|part| part.kind.ends_with(kind)) else {
            return Ok(Rc::default());
        };
        if let Some(sheet) = sheets.get(&part.target) {
            return Ok(Rc::clone(sheet));
        }
        let Some(bytes) = self.part(&part.target)? else {
            return Ok(Rc::default());
        };
        let mut sheet = sheet(&bytes)?;
        if kind == "/slideLayout" {
            let rels = self.relationships(&part.target)?;
            sheet.master = Some(self.sheet_of(&rels, "/slideMaster", sheets)?);
        }
        let sheet = Rc::new(sheet);
        sheets.insert(part.target.clone(), Rc::clone(&sheet));
        Ok(sheet)
    }
}

/// The path in the package of a target written in a part of `folder`.
fn resolve(folder: &str, target: &str) -> String {
    let mut path: Vec<&str> = match target.starts_with('/') {
        true => Vec::new(),
        false => folder.split('/').collect(),
    };
    for step in target.split('/') {
        match step {
            "" | "." => {}
            ".." => {
                path.pop();
            }
            step => path.push(step),
        }
    }
    path.join("/")
}

/// The relationship ids of the slides, in order.
fn slide_ids(bytes: &[u8]) -> Result<Vec<String>> {
    let mut tokens = Tokens::new(bytes)?;
    let mut ids = Vec::new();
    while let Some(token) = tokens.next_token()? {
        if let Token::Start {
            name: "p:sldId",
            attrs,
            ..
        } = token
        {
            ids.extend(attr(attrs, "r:id").map(|id| id.into_owned()));
        }
    }
    Ok(ids)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Marker {
    None,
    Bullet,
    /// Numbered from here.
    Number(u64),
}

/// The marker an element of a paragraph's or level's properties sets.
fn marker(name: &str, attrs: &str) -> Option<Marker> {
    match name {
        "a:buNone" => Some(Marker::None),
        "a:buChar" | "a:buBlip" => Some(Marker::Bullet),
        "a:buAutoNum" => {
            let start = attr(attrs, "startAt").and_then(|start| start.parse().ok());
            Some(Marker::Number(start.unwrap_or(1)))
        }
        _ => None,
    }
}

/// The marker of each of the nine levels, where one is set.
type Levels = [Option<Marker>; 9];

/// The place on a slide that a shape fills.
#[derive(Debug, Clone, Default)]
struct Placeholder {
    kind: String,
    idx: String,
}

impl Placeholder {
    fn new(attrs: &str) -> Placeholder {
        let value = |name: &str| attr(attrs, name).unwrap_or_default().into_owned();
        Placeholder {
            kind: value("type"),
            idx: value("idx"),
        }
    }

    fn is_title(&self) -> bool {
        matches!(self.kind.as_str(), "title" | "ctrTitle")
    }

    /// Whether it repeats on every slide.
    fn is_furniture(&self) -> bool {
        matches!(self.kind.as_str(), "sldNum" | "dt" | "ftr" | "hdr")
    }
}

/// What a layout or a master says about markers.
#[derive(Default)]
struct Sheet {
    places: Vec<(Placeholder, Levels)>,
    /// A master's for all text in placeholders but titles.
    body: Levels,
    master: Option<Rc<Sheet>>,
}

impl Sheet {
    /// What this layout and its master set for a slide's placeholder, nearest
    /// first.
    fn levels(&self, place: &Placeholder) -> Vec<Levels> {
        let mut found = Vec::new();
        let same = |(other, _): &&(Placeholder, Levels)| match place.idx.is_empty() {
            true => other.kind == place.kind,
            false => other.idx == place.idx,
        };
        found.extend(self.places.iter().find(same).map(|(_, levels)| *levels));
        if let Some(master) = &self.master {
            let body = |(other, _): &&(Placeholder, Levels)| other.kind == "body";
            found.extend(master.places.iter().find(body).map(|(_, levels)| *levels));
            found.push(master.body);
        }
        found
    }
}

/// The level `a:lvl1pPr` to `a:lvl9pPr` is for, from 0.
fn level_of(name: &str) -> Option<usize> {
    let level = name.strip_prefix("a:lvl")?.strip_suffix("pPr")?;
    let level: usize = level.parse().ok()?;
    (1..=9).contains(&level).then(|| level - 1)
}

fn sheet(bytes: &[u8]) -> Result<Sheet> {
    let mut tokens = Tokens::new(bytes)?;
    let mut sheet = Sheet::default();
    let (mut place, mut levels, mut level) = (None, Levels::default(), None);
    // In a list style, not in the properties of the sheet's own text.
    let mut in_style = false;
    while let Some(token) = tokens.next_token()? {
        match token {
            Token::Start { name: "p:sp", .. } => (place, levels) = (None, Levels::default()),
            Token::End("p:sp") => {
                if let Some(place) = place.take() {
                    sheet.places.push((place, levels));
                }
            }
            Token::Start {
                name: "p:ph",
                attrs,
                ..
            } => place = Some(Placeholder::new(attrs)),
            Token::Start {
                name: "p:bodyStyle",
                ..
            } => (levels, in_style) = (Levels::default(), true),
            Token::End("p:bodyStyle") => (sheet.body, in_style) = (levels, false),
            Token::Start {
                name: "a:lstStyle",
                self_closing,
                ..
            } => in_style = !self_closing,
            Token::End("a:lstStyle") => in_style = false,
            Token::Start { name, attrs, .. } if in_style => {
                level = level_of(name).or(level);
                if let (Some(level), Some(marker)) = (level, marker(name, attrs)) {
                    levels[level] = Some(marker);
                }
            }
            _ => {}
        }
    }
    Ok(sheet)
}

#[derive(Default)]
struct Paragraph {
    level: usize,
    marker: Option<Marker>,
    pieces: Vec<Piece>,
}

/// The formatting of a run.
#[derive(Default, Clone)]
struct Format {
    bold: bool,
    italic: bool,
    code: bool,
    link: Option<Link>,
}

/// The title and the content of a slide.
fn walk(bytes: &[u8], rels: &Relationships, layout: &Sheet) -> Result<(Vec<Piece>, Builder)> {
    let (mut title, mut out) = (Vec::new(), Builder::default());
    let mut lists = Lists::default();
    let mut tokens = Tokens::new(bytes)?;
    let mut skip = 0u32;
    let mut place = Placeholder::default();
    // The shape's own, then its layout's and its master's.
    let mut levels: Vec<Levels> = vec![Levels::default()];
    let mut style_level = None;
    let (mut in_style, mut in_props, mut in_text) = (false, false, false);
    let mut paragraph: Option<Paragraph> = None;
    let mut format = Format::default();
    let mut table = TableReader::default();
    let mut merged = false;
    while let Some(token) = tokens.next_token()? {
        // The older stand-in for what comes before it.
        match token {
            Token::Start {
                name: "mc:Fallback",
                self_closing: false,
                ..
            } => skip += 1,
            Token::End("mc:Fallback") => skip = skip.saturating_sub(1),
            _ => {}
        }
        if skip > 0 {
            continue;
        }
        match token {
            Token::Start {
                name: "p:sp" | "p:graphicFrame" | "p:pic",
                ..
            } => {
                place = Placeholder::default();
                levels = vec![Levels::default()];
                lists.end(&mut out);
            }
            Token::Start {
                name: "p:ph",
                attrs,
                ..
            } => {
                place = Placeholder::new(attrs);
                if !place.is_title() {
                    levels.extend(layout.levels(&place));
                }
            }
            Token::Start {
                name: "a:lstStyle",
                self_closing,
                ..
            } => in_style = !self_closing,
            Token::End("a:lstStyle") => (in_style, style_level) = (false, None),
            Token::Start { name, attrs, .. } if in_style => {
                style_level = level_of(name).or(style_level);
                if let (Some(level), Some(marker)) = (style_level, marker(name, attrs)) {
                    levels[0][level] = Some(marker);
                }
            }
            Token::Start {
                name: "a:tbl",
                self_closing: false,
                ..
            } => table.start(),
            Token::End("a:tbl") => {
                if let Some(block) = table.end() {
                    out.block(block);
                }
            }
            Token::Start {
                name: "a:tblPr",
                attrs,
                ..
            } if attr(attrs, "firstRow").is_some_and(|on| on == "1" || on == "true") => {
                table.header();
            }
            Token::Start {
                name: "a:tc",
                attrs,
                ..
            } => merged = attr(attrs, "hMerge").is_some_and(|on| on == "1" || on == "true"),
            // A cell that the one before it covers is no cell.
            Token::End("a:tc") if !merged => table.end_cell(),
            Token::End("a:tr") => table.end_row(),
            Token::Start {
                name: "a:p",
                self_closing: false,
                ..
            } => paragraph = Some(Paragraph::default()),
            Token::End("a:p") => {
                let Some(p) = paragraph.take() else { continue };
                if table.depth > 0 {
                    table.paragraph(p.pieces);
                    continue;
                }
                if place.is_title() {
                    if !title.is_empty() && !p.pieces.is_empty() {
                        title.push(Piece::Break { link: None });
                    }
                    title.extend(p.pieces);
                    continue;
                }
                if place.is_furniture() {
                    continue;
                }
                let set = levels.iter().find_map(|levels| levels[p.level]);
                let start = match p.marker.or(set) {
                    Some(Marker::Bullet) => None,
                    Some(Marker::Number(start)) => Some(start),
                    Some(Marker::None) | None => {
                        lists.end(&mut out);
                        out.text(p.pieces);
                        continue;
                    }
                };
                // An empty paragraph shows no marker.
                let content = inlines(p.pieces);
                if !content.is_empty() {
                    lists.item(p.level as u32, start, content, &mut out);
                }
            }
            Token::Start {
                name: "a:pPr",
                attrs,
                self_closing,
            } => {
                in_props = !self_closing;
                if let Some(p) = &mut paragraph {
                    let level = attr(attrs, "lvl").and_then(|level| level.parse().ok());
                    p.level = level.unwrap_or(0usize).min(8);
                }
            }
            Token::End("a:pPr") => in_props = false,
            Token::Start { name, attrs, .. } if in_props => {
                if let Some(p) = &mut paragraph {
                    p.marker = marker(name, attrs).or(p.marker);
                }
            }
            Token::Start {
                name: "a:r" | "a:fld",
                ..
            } => format = Format::default(),
            Token::Start { name: "a:br", .. } => {
                if let Some(p) = &mut paragraph {
                    p.pieces.push(Piece::Break { link: None });
                }
            }
            Token::Start {
                name: "a:rPr",
                attrs,
                ..
            } => {
                let on = |name| attr(attrs, name).is_some_and(|on| on == "1" || on == "true");
                (format.bold, format.italic) = (on("b"), on("i"));
            }
            Token::Start {
                name: "a:latin",
                attrs,
                ..
            } => {
                let font = attr(attrs, "typeface").unwrap_or_default();
                format.code = MONOSPACE.contains(&font.to_ascii_lowercase().as_str());
            }
            Token::Start {
                name: "a:hlinkClick",
                attrs,
                ..
            } => {
                let link = attr(attrs, "r:id").and_then(|id| rels.get(id.as_ref()));
                let tooltip = attr(attrs, "tooltip").unwrap_or_default().into_owned();
                format.link = link
                    .filter(|link| link.external)
                    .map(|link| (link.target.clone(), tooltip));
            }
            Token::Start {
                name: "a:t",
                self_closing,
                ..
            } => in_text = !self_closing,
            Token::End("a:t") => in_text = false,
            Token::Text(text) if in_text => {
                if let Some(p) = &mut paragraph {
                    p.pieces.push(Piece::Text {
                        text: text.into_owned(),
                        bold: format.bold,
                        italic: format.italic,
                        code: format.code,
                        link: format.link.clone(),
                    });
                }
            }
            _ => {}
        }
    }
    Ok((title, out))
}
