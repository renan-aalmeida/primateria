//! PPTX presentations (ECMA-376 PresentationML) into the document IR.

use std::collections::HashMap;
use std::rc::Rc;

use primateria_core::picture::Jpeg;
use primateria_core::table::TableBuilder;
use primateria_core::{
    picture, Align, Block, DecodeContext, Decoder, Document, Error, Inline, Limits, Object, Result,
};

use crate::docx::{drop_look, inlines, linked, Builder, Link, Piece, TableReader, MONOSPACE};
use crate::media::{cropped, extent, Size};
use crate::xml::{attr, Token, Tokens};
use crate::zip::Archive;

/// Decodes the text of the slides, in order, hidden ones too: a slide's title is a
/// level 1 heading (a slide without one starts after a thematic break), its
/// bulleted and numbered paragraphs are lists, nested by their level, as the slide,
/// its layout and its master say; other text is paragraphs, and code where all of
/// it is in a monospace font. Bold, italic and code text, hyperlinks to external
/// targets and line breaks are kept. The first row of a table is a header when the
/// table's look says so; merged cells, and the alignment that all the paragraphs of
/// a column have, are kept. Text comes in the order of the slide's shapes, which is
/// what a screen reader says. A picture is a paragraph of its own, a `data:` URL
/// with its description and size, but for the size of a cropped one, which comes
/// whole. Left out: speaker notes, slide numbers, dates and footers, charts,
/// SmartArt, and the pictures of backgrounds and layouts.
///
/// Errors: `Corrupt("office: ...")`/`Corrupt("zip: ...")` for a damaged
/// package; `LimitExceeded("data nodes")` for more covered table cells in a slide
/// than the data node limit.
#[derive(Debug, Default, Clone, Copy)]
pub struct PptxDecoder;

const MAIN: &str = "ppt/presentation.xml";

impl Decoder for PptxDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let mut package = Package::open(input, limits)?;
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
            let (title, content) = walk(&slide, &rels, &layout, &mut package)?;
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

pub(crate) struct Relationship {
    kind: String,
    /// The path in the package, or the address when `external`.
    pub(crate) target: String,
    pub(crate) external: bool,
}

pub(crate) type Relationships = HashMap<String, Relationship>;

pub(crate) struct Package<'a> {
    archive: Archive<'a>,
    pub(crate) limits: &'a Limits,
    /// Bytes of parts so far: a small file can name one large part many times.
    read: usize,
}

impl<'a> Package<'a> {
    pub(crate) fn open(input: &'a [u8], limits: &'a Limits) -> Result<Package<'a>> {
        Ok(Package {
            archive: Archive::open(input)?,
            limits,
            read: 0,
        })
    }

    /// The picture at `path`, as a `data:` URL, or `None` when there is none or it is
    /// of no known kind. `size` is what the document says of it, and comes back as that
    /// of the picture upright: these programs do not turn a JPEG file.
    pub(crate) fn picture(&mut self, path: &str, size: Size) -> Result<Option<(String, Size)>> {
        let Some(bytes) = self.part(path)? else {
            return Ok(None);
        };
        let on_its_side = || Jpeg::read(&bytes).is_some_and(|jpeg| jpeg.orientation >= 5);
        let size = match size != Size::default() && on_its_side() {
            true => (size.1, size.0),
            false => size,
        };
        Ok(picture::to_url(&bytes).map(|url| (url, size)))
    }

    /// `picture` of what a part refers to as `id`, which may be elsewhere.
    pub(crate) fn related_picture(
        &mut self,
        id: &str,
        rels: &Relationships,
        size: Size,
    ) -> Result<Option<(String, Size)>> {
        match rels.get(id) {
            Some(part) if part.external => Ok(Some((part.target.clone(), size))),
            Some(part) => self.picture(&part.target, size),
            None => Ok(None),
        }
    }

    pub(crate) fn part(&mut self, path: &str) -> Result<Option<Vec<u8>>> {
        let part = self.archive.read(path, self.limits)?;
        self.read += part.as_ref().map_or(0, Vec::len);
        self.limits.check_input_len(self.read)?;
        Ok(part)
    }

    /// What the part at `path` refers to, by id.
    pub(crate) fn relationships(&mut self, path: &str) -> Result<Relationships> {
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
pub(crate) fn resolve(folder: &str, target: &str) -> String {
    let mut path: Vec<&str> = match target.starts_with('/') {
        true => Vec::new(),
        false => folder.split('/').filter(|step| !step.is_empty()).collect(),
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
    side: Option<Align>,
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

/// A picture on a slide.
#[derive(Default)]
struct Picture {
    /// That of its file.
    id: String,
    alt: String,
    size: Size,
    crop: bool,
}

/// Ends a cell of a table, `covered` by another or not.
fn end_cell(
    table: &mut TableReader,
    covered: Option<fn(&mut TableBuilder)>,
    limits: &Limits,
) -> Result<()> {
    match covered {
        Some(covered) => table.cover(covered, 1, limits),
        None => {
            table.end_cell();
            Ok(())
        }
    }
}

/// The title and the content of a slide.
fn walk(
    bytes: &[u8],
    rels: &Relationships,
    layout: &Sheet,
    package: &mut Package<'_>,
) -> Result<(Vec<Piece>, Builder)> {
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
    // What covers the current cell.
    let mut merged: Option<fn(&mut TableBuilder)> = None;
    // The picture being read.
    let mut picture: Option<Picture> = None;
    // How much larger what is in each open group is than it says, and the size of the
    // latest group.
    let mut scales: Vec<(f64, f64)> = Vec::new();
    let mut group = Size::default();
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
                name: name @ ("p:sp" | "p:graphicFrame" | "p:pic"),
                ..
            } => {
                place = Placeholder::default();
                levels = vec![Levels::default()];
                lists.end(&mut out);
                picture = (name == "p:pic").then(Picture::default);
                format = Format::default();
            }
            Token::End("p:pic") => {
                let Some(Picture {
                    id,
                    alt,
                    size,
                    crop,
                }) = picture.take()
                else {
                    continue;
                };
                let scale = scales.last().copied().unwrap_or((1.0, 1.0));
                let scaled = |side: Option<u32>, by: f64| {
                    let side = (f64::from(side?) * by).round() as u32;
                    Some(side).filter(|&side| side > 0)
                };
                let size = match crop {
                    true => Size::default(),
                    false => (scaled(size.0, scale.0), scaled(size.1, scale.1)),
                };
                if let Some((url, size)) = package.related_picture(&id, rels, size)? {
                    let link = format.link.take();
                    out.text(vec![Piece::Picture {
                        url,
                        alt,
                        link,
                        size,
                    }]);
                }
            }
            Token::Start {
                name: "p:grpSp",
                self_closing: false,
                ..
            } => {
                scales.push(scales.last().copied().unwrap_or((1.0, 1.0)));
                group = Size::default();
            }
            Token::End("p:grpSp") => {
                scales.pop();
            }
            Token::Start {
                name: "a:ext",
                attrs,
                ..
            } if attr(attrs, "cx").is_some() => match &mut picture {
                Some(picture) => picture.size = extent(attrs),
                None => group = extent(attrs),
            },
            Token::Start {
                name: "a:chExt",
                attrs,
                ..
            } => {
                let by = |outer: Option<u32>, inner: Option<u32>| match (outer, inner) {
                    (Some(outer), Some(inner)) => f64::from(outer) / f64::from(inner),
                    _ => 1.0,
                };
                let inner = extent(attrs);
                if let Some(scale) = scales.last_mut() {
                    scale.0 *= by(group.0, inner.0);
                    scale.1 *= by(group.1, inner.1);
                }
            }
            Token::Start { name, attrs, .. }
                if picture.is_some() && matches!(name, "p:cNvPr" | "a:blip" | "a:srcRect") =>
            {
                let picture = picture.get_or_insert_default();
                let value = |name| attr(attrs, name).map(|value| value.into_owned());
                match name {
                    "p:cNvPr" => picture.alt = value("descr").unwrap_or_default(),
                    "a:blip" => {
                        let id = value("r:embed").or_else(|| value("r:link"));
                        picture.id = id.unwrap_or_default();
                    }
                    _ => picture.crop = cropped(attrs, ["l", "t", "r", "b"]),
                }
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
                self_closing,
            } => {
                let on = |name| attr(attrs, name).is_some_and(|on| on == "1" || on == "true");
                merged = match (on("hMerge"), on("vMerge")) {
                    (true, _) => Some(TableBuilder::covered),
                    (_, true) => Some(TableBuilder::below),
                    _ => None,
                };
                if self_closing {
                    end_cell(&mut table, merged, package.limits)?;
                }
            }
            Token::End("a:tc") => end_cell(&mut table, merged, package.limits)?,
            Token::End("a:tr") => table.end_row(),
            Token::Start {
                name: "a:p",
                self_closing: false,
                ..
            } => paragraph = Some(Paragraph::default()),
            Token::End("a:p") => {
                let Some(p) = paragraph.take() else { continue };
                if table.depth > 0 {
                    table.paragraph(p.pieces, p.side);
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
                    p.side = match attr(attrs, "algn").as_deref() {
                        Some("l") => Some(Align::Left),
                        Some("ctr") => Some(Align::Center),
                        Some("r") => Some(Align::Right),
                        _ => None,
                    };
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
            } => format.link = linked(attrs, "tooltip", rels),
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

#[cfg(test)]
mod tests {
    use primateria_core::{Span, Table};

    use super::*;

    /// The table of a slide whose table holds `rows`.
    fn table(rows: &[&str]) -> Block {
        let rows: String = rows.iter().map(|r| format!("<a:tr>{r}</a:tr>")).collect();
        let xml = format!(r#"<a:tbl><a:tblPr firstRow="1"/>{rows}</a:tbl>"#);
        let empty = crate::zip::write::<&str>(&[]).unwrap();
        let limits = Limits::default();
        let mut package = Package::open(&empty, &limits).unwrap();
        let (_, out) = walk(
            xml.as_bytes(),
            &Relationships::default(),
            &Sheet::default(),
            &mut package,
        )
        .unwrap();
        out.finish(&limits).unwrap().remove(0)
    }

    fn cell(attrs: &str, text: &str) -> String {
        format!("<a:tc{attrs}><a:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></a:txBody></a:tc>")
    }

    /// With the row, column, rows and columns of each merged cell.
    fn expected(rows: &[&[&str]], spans: &[[usize; 4]]) -> Block {
        let inline = |text: &&str| match *text {
            "" => Vec::new(),
            text => vec![Inline::Text(text.into())],
        };
        let row = |row: &&[&str]| row.iter().map(inline).collect();
        let mut table = Table::new(true, rows.iter().map(row).collect());
        let span = |&[row, column, rows, columns]: &[usize; 4]| Span {
            row,
            column,
            rows,
            columns,
        };
        table.spans = spans.iter().map(span).collect();
        Block::Table(table)
    }

    #[test]
    fn merged_cells_keep_the_columns() {
        let plain = |text| cell("", text);
        for (across, below) in [
            (cell(r#" hMerge="1""#, ""), cell(r#" vMerge="1""#, "")),
            (
                r#"<a:tc hMerge="1"/>"#.into(),
                r#"<a:tc vMerge="1"/>"#.into(),
            ),
        ] {
            let rows = [
                plain("Item") + &plain("Jan") + &plain("Fev") + &plain("Total"),
                plain("A") + &cell(r#" gridSpan="2""#, "sem venda") + &across + &plain("0"),
                cell(r#" rowSpan="2""#, "B") + &plain("1") + &plain("2") + &plain("3"),
                below + &plain("4") + &plain("5") + &plain("9"),
            ];
            assert_eq!(
                table(&rows.each_ref().map(String::as_str)),
                expected(
                    &[
                        &["Item", "Jan", "Fev", "Total"],
                        &["A", "sem venda", "", "0"],
                        &["B", "1", "2", "3"],
                        &["", "4", "5", "9"],
                    ],
                    &[[1, 1, 1, 2], [2, 0, 2, 1]]
                )
            );
            // The border between two columns is a little off in the first row.
            let wide = |text| cell(r#" gridSpan="2""#, text) + &across;
            let rows = [plain("Item") + &wide("Value"), wide("Bolt") + &plain("4")];
            assert_eq!(
                table(&rows.each_ref().map(String::as_str)),
                expected(&[&["Item", "Value"], &["Bolt", "4"]], &[])
            );
        }
    }

    #[test]
    fn a_cell_merged_both_ways() {
        let start = cell(r#" rowSpan="2" gridSpan="2""#, "a") + r#"<a:tc rowSpan="2" hMerge="1"/>"#;
        let goes_on = r#"<a:tc gridSpan="2" vMerge="1"/><a:tc hMerge="1" vMerge="1"/>"#;
        let plain = |text| cell("", text);
        assert_eq!(
            table(&[
                &(start + &plain("b")),
                &(goes_on.to_owned() + &plain("c")),
                &(plain("d") + &plain("e") + &plain("f")),
            ]),
            expected(
                &[&["a", "", "b"], &["", "", "c"], &["d", "e", "f"]],
                &[[0, 0, 2, 2]]
            )
        );
    }

    #[test]
    fn columns_keep_their_alignment() {
        let row: String = ["ctr", "r", "just", "l"]
            .map(|side| {
                let align = format!(r#"<a:p><a:pPr algn="{side}"/>"#);
                cell("", "x").replace("<a:p>", &align)
            })
            .concat();
        let (l, c, r) = (Align::Left, Align::Center, Align::Right);
        match table(&[&row]) {
            Block::Table(table) => assert_eq!(table.align, [Some(c), Some(r), None, Some(l)]),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_self_closing_cell_is_a_cell() {
        let row = cell("", "a") + "<a:tc/>" + &cell("", "b");
        assert_eq!(table(&[&row]), expected(&[&["a", "", "b"]], &[]));
    }

    #[test]
    fn a_covered_cell_with_text_keeps_it_in_its_column() {
        let row = cell("", "a") + &cell(r#" hMerge="1""#, "hidden") + &cell("", "b");
        assert_eq!(table(&[&row]), expected(&[&["a", "hidden", "b"]], &[]));
    }
}
