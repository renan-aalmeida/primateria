//! OpenDocument text and presentations (ODF 1.3, `content.xml` and
//! `styles.xml`) into the document IR.

use std::collections::HashMap;

use primateria_core::picture::pixels;
use primateria_core::table::TableBuilder;
use primateria_core::{
    Align, Block, DecodeContext, Decoder, Document, Error, Limits, Object, Result,
};

use crate::docx::{
    code_line, image, inlines, pictured, Builder, Kind, Link, Piece, TableReader, MONOSPACE,
};
use crate::media::Size;
use crate::pptx::{add_slide, resolve, Lists, Package};
use crate::xml::{attr, Token, Tokens};

/// Decodes the body text: headings (`text:h` by outline level), paragraphs, lists
/// (numbered or bulleted as their list style, or an item's `text:style-override`,
/// says, from its start value), quotes and code blocks by paragraph style
/// (`Quotations`, `Preformatted Text`, as LibreOffice and pandoc name them), a
/// `Horizontal Line` paragraph as a thematic break, bold, italic and code (a
/// `Source Text` style or a monospace font) from styles, links, line breaks and
/// tabs; tables as for DOCX, the first row a header when it is in
/// `table:table-header-rows` (its paragraph style's bold is the header's look, as a
/// heading's is), with merged cells (`table:covered-table-cell`) and the alignment
/// that all the paragraphs of a column have. A picture is a `data:` URL with its
/// description and size, but for the size of a cropped one, which comes whole. Left
/// out: footnotes, comments, text boxes, tables of contents, tracked deletions.
///
/// Errors: `Corrupt("office: ...")`/`Corrupt("zip: ...")` for a damaged
/// package; core's `check_data_depth` for list nesting;
/// `LimitExceeded("data nodes")` for more covered table cells than the data node
/// limit.
#[derive(Debug, Default, Clone, Copy)]
pub struct OdtDecoder;

impl Decoder for OdtDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        decode(input, ctx.limits(), "office:text")
    }
}

/// Decodes the text of the slides, in order, as `PptxDecoder` does: a title is
/// a level 1 heading, and a slide without one starts after a thematic break;
/// the rest is as in `OdtDecoder`. A table's first row is a header when the
/// table styles it as one. Left out: speaker notes, slide numbers, dates and
/// footers, charts, and the pictures of backgrounds.
///
/// Errors: as `OdtDecoder`.
#[derive(Debug, Default, Clone, Copy)]
pub struct OdpDecoder;

const SLIDES: &str = "office:presentation";

impl Decoder for OdpDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        decode(input, ctx.limits(), SLIDES)
    }
}

fn decode<'a>(input: &[u8], limits: &Limits, body: &str) -> Result<Object<'a>> {
    limits.check_input_len(input.len())?;
    let mut package = Package::open(input, limits)?;
    let content = package
        .part("content.xml")?
        .ok_or(Error::Corrupt("odf: no content.xml"))?;
    let mut styles = Styles::default();
    if let Some(bytes) = package.part("styles.xml")? {
        styles.read(&bytes)?;
    }
    styles.read(&content)?;
    let blocks = walk(&content, &styles, body, limits, &mut package)?;
    Ok(Object::Document(Document { blocks }))
}

/// Text formatting a style sets; `None` inherits.
#[derive(Default, Clone, Copy)]
struct Props {
    bold: Option<bool>,
    italic: Option<bool>,
    code: Option<bool>,
}

#[derive(Default)]
struct Style {
    parent: Option<String>,
    props: Props,
    /// What the style's own name makes of a paragraph or run.
    kind: Option<Named>,
    /// Draws a line under the paragraph: an empty one is a rule.
    border: Option<bool>,
    /// The alignment it sets; `None` for justified.
    side: Option<Option<Align>>,
    /// Shows only a part of a picture.
    crop: Option<bool>,
}

#[derive(Clone, Copy, PartialEq)]
enum Named {
    Paragraph(Kind),
    Rule,
}

#[derive(Default)]
struct Styles {
    styles: HashMap<String, Style>,
    /// Fonts by declared name: fixed pitch or a known monospace family.
    fixed_fonts: Vec<String>,
    /// (list style, level from 1) → (bullet, start).
    lists: HashMap<(String, u32), (bool, u64)>,
}

/// A style name as shown: ODF writes a space in a name as `_20_`.
fn shown(name: &str) -> String {
    name.replace("_20_", " ").to_ascii_lowercase()
}

impl Styles {
    fn read(&mut self, bytes: &[u8]) -> Result<()> {
        let mut tokens = Tokens::new(bytes)?;
        let (mut current, mut list) = (None::<String>, None::<String>);
        while let Some(token) = tokens.next_token()? {
            match token {
                Token::Start {
                    name: "style:font-face",
                    attrs,
                    ..
                } => {
                    let family = attr(attrs, "svg:font-family").unwrap_or_default();
                    let family = family.trim_matches(['\'', '"']).to_ascii_lowercase();
                    let fixed = attr(attrs, "style:font-pitch").is_some_and(|p| p == "fixed")
                        || MONOSPACE.contains(&family.as_str());
                    if let (true, Some(name)) = (fixed, attr(attrs, "style:name")) {
                        self.fixed_fonts.push(name.into_owned());
                    }
                }
                Token::Start {
                    name: "style:style",
                    attrs,
                    self_closing,
                } => {
                    let Some(name) = attr(attrs, "style:name").map(|n| n.into_owned()) else {
                        continue;
                    };
                    let display = attr(attrs, "style:display-name")
                        .map_or_else(|| shown(&name), |d| d.to_ascii_lowercase());
                    let kind = match display.as_str() {
                        "quotations" | "quote" | "block text" => {
                            Some(Named::Paragraph(Kind::Quote))
                        }
                        "preformatted text" | "source code" => Some(Named::Paragraph(Kind::Code)),
                        "horizontal line" => Some(Named::Rule),
                        "title" => Some(Named::Paragraph(Kind::Heading(1))),
                        _ => display
                            .strip_prefix("heading ")
                            .and_then(|n| n.parse().ok())
                            .filter(|n| (1..=6).contains(n))
                            .map(|n| Named::Paragraph(Kind::Heading(n))),
                    };
                    let mut props = Props::default();
                    match display.as_str() {
                        "source text" | "verbatim char" | "teletype" => props.code = Some(true),
                        "strong emphasis" | "strong" => props.bold = Some(true),
                        "emphasis" => props.italic = Some(true),
                        _ => {}
                    }
                    let style = Style {
                        parent: attr(attrs, "style:parent-style-name").map(|p| p.into_owned()),
                        props,
                        kind,
                        ..Style::default()
                    };
                    self.styles.insert(name.clone(), style);
                    current = (!self_closing).then_some(name);
                }
                Token::End("style:style") => current = None,
                Token::Start {
                    name: "style:paragraph-properties",
                    attrs,
                    ..
                } => {
                    let Some(style) = current.as_ref().and_then(|c| self.styles.get_mut(c)) else {
                        continue;
                    };
                    if let Some(line) =
                        attr(attrs, "fo:border-bottom").or_else(|| attr(attrs, "fo:border"))
                    {
                        style.border = Some(line != "none");
                    }
                    if let Some(side) = attr(attrs, "fo:text-align") {
                        style.side = Some(match side.as_ref() {
                            "start" | "left" => Some(Align::Left),
                            "center" => Some(Align::Center),
                            "end" | "right" => Some(Align::Right),
                            _ => None,
                        });
                    }
                }
                Token::Start {
                    name: "style:graphic-properties",
                    attrs,
                    ..
                } => {
                    let style = current.as_ref().and_then(|c| self.styles.get_mut(c));
                    if let (Some(style), Some(clip)) = (style, attr(attrs, "fo:clip")) {
                        style.crop = Some(clip.contains(|c| matches!(c, '1'..='9')));
                    }
                }
                Token::Start {
                    name: "style:text-properties",
                    attrs,
                    ..
                } => {
                    let Some(style) = current.as_ref().and_then(|c| self.styles.get_mut(c)) else {
                        continue;
                    };
                    if let Some(weight) = attr(attrs, "fo:font-weight") {
                        style.props.bold =
                            Some(weight == "bold" || weight.parse::<u32>().is_ok_and(|w| w >= 600));
                    }
                    if let Some(slant) = attr(attrs, "fo:font-style") {
                        style.props.italic = Some(slant == "italic" || slant == "oblique");
                    }
                    if let Some(font) = attr(attrs, "style:font-name") {
                        style.props.code = Some(self.fixed_fonts.iter().any(|f| *f == font));
                    }
                }
                Token::Start {
                    name: "text:list-style",
                    attrs,
                    self_closing: false,
                } => list = attr(attrs, "style:name").map(|n| n.into_owned()),
                Token::End("text:list-style") => list = None,
                Token::Start {
                    name:
                        tag @ ("text:list-level-style-number"
                        | "text:list-level-style-bullet"
                        | "text:list-level-style-image"),
                    attrs,
                    ..
                } => {
                    let (Some(list), Some(level)) = (
                        &list,
                        attr(attrs, "text:level").and_then(|l| l.parse().ok()),
                    ) else {
                        continue;
                    };
                    // A number style with no number shown (`num-format=""`) is a plain list.
                    let numbered = tag == "text:list-level-style-number"
                        && attr(attrs, "style:num-format").is_some_and(|f| !f.is_empty());
                    let start = attr(attrs, "text:start-value")
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(1);
                    self.lists.insert((list.clone(), level), (!numbered, start));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// A style's formatting with what its parents set, nearest first.
    fn props(&self, name: &str) -> Props {
        let mut props = Props::default();
        let mut next = Some(name);
        for _ in 0..16 {
            let Some(style) = next.and_then(|n| self.styles.get(n)) else {
                break;
            };
            props.bold = props.bold.or(style.props.bold);
            props.italic = props.italic.or(style.props.italic);
            props.code = props.code.or(style.props.code);
            next = style.parent.as_deref();
        }
        props
    }

    /// What the style, or the nearest of those it inherits from, sets.
    fn nearest<T>(&self, name: &str, set: impl Fn(&Style) -> Option<T>) -> Option<T> {
        let mut style = self.styles.get(name)?;
        for _ in 0..16 {
            let found = set(style);
            if found.is_some() {
                return found;
            }
            style = self.styles.get(style.parent.as_ref()?)?;
        }
        None
    }

    /// Whether a paragraph style draws a line under it.
    fn bordered(&self, name: &str) -> bool {
        self.nearest(name, |style| style.border).unwrap_or(false)
    }

    /// The alignment that a paragraph style sets.
    fn side(&self, name: &str) -> Option<Align> {
        self.nearest(name, |style| style.side)?
    }

    /// What the nearest named style in a paragraph style's chain makes of it.
    fn kind(&self, name: &str) -> Option<Named> {
        self.nearest(name, |style| style.kind)
    }

    /// The size a frame says a picture has.
    fn size(&self, attrs: &str) -> Size {
        let style = attr(attrs, "draw:style-name").unwrap_or_default();
        if self.nearest(&style, |style| style.crop).unwrap_or(false) {
            return Size::default();
        }
        let side = |name| pixels(&attr(attrs, name)?);
        (side("svg:width"), side("svg:height"))
    }
}

/// Whether an element's content is not body text. On a slide, all text is in
/// frames and shapes.
fn skipped(name: &str, attrs: &str, slides: bool) -> bool {
    match name {
        "text:note" | "office:annotation" | "text:tracked-changes" => true,
        "text:table-of-content" | "text:alphabetical-index" | "text:bibliography" => true,
        "presentation:notes" => true,
        "draw:frame" | "draw:custom-shape" if slides => attr(attrs, "presentation:class")
            .is_some_and(|class| {
                matches!(&*class, "page-number" | "date-time" | "footer" | "header")
            }),
        "draw:frame" | "draw:custom-shape" => true,
        _ => false,
    }
}

/// A paragraph being read.
#[derive(Default)]
struct Paragraph {
    heading: Option<u8>,
    style: Option<String>,
    pieces: Vec<Piece>,
    /// The last character was white space, which ODF collapses.
    space: bool,
}

/// An open list: its style name, id, depth from 1, and whether the current
/// item already has a paragraph.
struct List {
    style: Option<String>,
    id: String,
    depth: u32,
    item_started: bool,
    /// The number the current item restarts at (`text:start-value`).
    restart: Option<u64>,
    /// The current item's own list style (`text:style-override`).
    item_style: Option<String>,
}

#[derive(Clone, Copy, Default)]
struct Format {
    bold: bool,
    italic: bool,
    code: bool,
}

/// The picture of a frame, which may have it in more than one kind.
#[derive(Default)]
struct Picture {
    /// Its address, and the size it is shown at.
    found: Option<(String, Size)>,
    alt: String,
    in_alt: bool,
    /// The size of the innermost frame.
    frame: Size,
}

impl Picture {
    fn new(frame: Size) -> Picture {
        Picture {
            frame,
            ..Picture::default()
        }
    }

    /// Takes what `token`, in a frame, says of its picture.
    fn read(
        &mut self,
        token: &Token<'_>,
        styles: &Styles,
        package: &mut Package<'_>,
    ) -> Result<()> {
        match token {
            Token::Start {
                name: "draw:frame",
                attrs,
                ..
            } => self.frame = styles.size(attrs),
            Token::Start {
                name: "draw:image",
                attrs,
                ..
            } => {
                // Every program reads these, and drawings often come with one.
                let plain = |(url, _): &(String, Size)| {
                    let kinds = ["data:image/png", "data:image/jpeg"];
                    kinds.iter().any(|kind| url.starts_with(kind))
                };
                if self.found.as_ref().is_some_and(plain) {
                    return Ok(());
                }
                let href = attr(attrs, "xlink:href").unwrap_or_default();
                let found = match href.contains("://") {
                    true => Some((href.into_owned(), self.frame)),
                    false => package.picture(&resolve("", &href), self.frame)?,
                };
                self.found = match found {
                    Some(found) if self.found.is_none() || plain(&found) => Some(found),
                    _ => self.found.take(),
                };
            }
            Token::Start {
                name: "svg:desc" | "svg:title",
                self_closing,
                ..
            } => {
                self.in_alt = !self_closing;
                // The description comes second, and says more.
                if self.in_alt {
                    self.alt.clear();
                }
            }
            Token::End("svg:desc" | "svg:title") => self.in_alt = false,
            Token::Text(text) if self.in_alt => self.alt.push_str(text),
            _ => {}
        }
        Ok(())
    }
}

fn walk(
    bytes: &[u8],
    styles: &Styles,
    body: &str,
    limits: &Limits,
    package: &mut Package<'_>,
) -> Result<Vec<Block>> {
    let mut tokens = Tokens::new(bytes)?;
    let slides = body == SLIDES;
    // The slides before this one, and this one's title.
    let (mut blocks, mut title) = (Vec::new(), Vec::new());
    let mut in_title = false;
    let mut slide_lists = slides.then(Lists::default);
    let mut out = Builder::default();
    let mut in_body = false;
    let mut skip = 0u32;
    // `None` out of frames.
    let mut frame: Option<Picture> = None;
    let mut paragraph: Option<Paragraph> = None;
    let mut formats: Vec<Format> = Vec::new();
    let mut link: Option<Link> = None;
    let mut lists: Vec<List> = Vec::new();
    let mut list_count = 0u32;
    let mut list_ids: HashMap<String, String> = HashMap::new();
    let mut last_list: Option<String> = None;
    let mut table = TableReader::default();
    let mut header_rows = false;
    // Columns that the last cell of the outer table has yet to cover; and of the
    // covered cell being read, the repeats in those and the ones past them.
    let (mut span, mut covered) = (0, (0, 1));
    // How many equal cells the one being read stands for.
    let mut times = 1;
    while let Some(token) = tokens.next_token()? {
        if !in_body {
            in_body = matches!(
                token,
                Token::Start { name, .. } if name == body
            );
            continue;
        }
        if let Some(frame) = &mut frame {
            frame.read(&token, styles, package)?;
        }
        if skip > 0 {
            match token {
                Token::Start {
                    self_closing: false,
                    ..
                } => skip += 1,
                Token::End(_) => skip -= 1,
                _ => {}
            }
            if skip > 0 {
                continue;
            }
        }
        if let Token::End("draw:frame") = token {
            let Picture { found, alt, .. } = frame.take().unwrap_or_default();
            if let Some((url, size)) = found {
                let link = link.clone();
                match &mut paragraph {
                    Some(p) => {
                        p.pieces.push(Piece::Picture {
                            url,
                            alt,
                            link,
                            size,
                        });
                        p.space = false;
                    }
                    None => out.block(Block::Paragraph(vec![image(url, alt, size)])),
                }
            }
        }
        let format = formats.last().copied().unwrap_or_default();
        match token {
            Token::End(name) if name == body => break,
            Token::Start {
                name,
                attrs,
                self_closing: false,
            } if skipped(name, attrs, slides) => {
                skip = 1;
                let is_frame = name == "draw:frame" && !slides;
                frame = is_frame.then(|| Picture::new(styles.size(attrs)));
            }
            Token::End("draw:page") => {
                let content = std::mem::take(&mut out).finish(limits)?;
                add_slide(std::mem::take(&mut title), content, &mut blocks);
            }
            Token::Start {
                name: name @ ("draw:frame" | "draw:custom-shape"),
                attrs,
                ..
            } => {
                frame = (name == "draw:frame").then(|| Picture::new(styles.size(attrs)));
                in_title = attr(attrs, "presentation:class").is_some_and(|class| class == "title");
                if let Some(lists) = &mut slide_lists {
                    lists.end(&mut out);
                }
            }
            Token::End("draw:frame" | "draw:custom-shape") => in_title = false,
            Token::Start {
                name: "table:table",
                attrs,
                self_closing: false,
            } => {
                table.start();
                if attr(attrs, "table:use-first-row-styles").is_some_and(|on| on == "true") {
                    table.header();
                }
            }
            Token::End("table:table") => {
                if let Some(block) = table.end() {
                    out.block(block);
                }
            }
            Token::Start {
                name: "table:table-header-rows",
                self_closing,
                ..
            } => {
                table.header();
                header_rows = !self_closing;
            }
            Token::End("table:table-header-rows") => header_rows = false,
            Token::Start {
                name: "table:table-cell",
                attrs,
                self_closing,
            } => {
                if table.depth == 1 {
                    let columns = attr(attrs, "table:number-columns-spanned")
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(1usize);
                    span = columns.saturating_sub(1);
                    times = repeated(attrs);
                }
                if self_closing {
                    table.end_cells(times, limits)?;
                }
            }
            Token::End("table:table-cell") => table.end_cells(times, limits)?,
            Token::Start {
                name: "table:covered-table-cell",
                attrs,
                self_closing,
            } => {
                if table.depth == 1 {
                    let cells = repeated(attrs);
                    let across = cells.min(span);
                    span -= across;
                    covered = (across, cells - across);
                }
                if self_closing {
                    cover(&mut table, covered, limits)?;
                }
            }
            Token::End("table:covered-table-cell") => {
                cover(&mut table, covered, limits)?;
            }
            // A span that found too few covered cells ends with its row.
            Token::Start {
                name: "table:table-row",
                ..
            } if table.depth == 1 => span = 0,
            Token::End("table:table-row") => table.end_row(),
            Token::Start {
                name: "text:list",
                attrs,
                self_closing: false,
            } => {
                let style = attr(attrs, "text:style-name")
                    .map(|s| s.into_owned())
                    .or_else(|| lists.last().and_then(|l| l.style.clone()));
                // A list that continues another keeps its numbering: by
                // `xml:id`, or the previous list for `continue-numbering`.
                let continued = attr(attrs, "text:continue-list")
                    .and_then(|other| list_ids.get(other.as_ref()).cloned())
                    .or_else(|| {
                        attr(attrs, "text:continue-numbering")
                            .filter(|c| c == "true")
                            .and(last_list.clone())
                    });
                let id = match (lists.last(), continued) {
                    (Some(outer), _) => outer.id.clone(),
                    (None, Some(id)) => id,
                    (None, None) => {
                        list_count += 1;
                        list_count.to_string()
                    }
                };
                if let Some(xml_id) = attr(attrs, "xml:id") {
                    list_ids.insert(xml_id.into_owned(), id.clone());
                }
                last_list = Some(id.clone());
                let depth = lists.len() as u32 + 1;
                lists.push(List {
                    style,
                    id,
                    depth,
                    item_started: false,
                    restart: None,
                    item_style: None,
                });
            }
            Token::End("text:list") => {
                lists.pop();
            }
            Token::Start {
                name: "text:list-item" | "text:list-header",
                attrs,
                ..
            } => {
                if let Some(list) = lists.last_mut() {
                    list.item_started = false;
                    list.restart = attr(attrs, "text:start-value").and_then(|v| v.parse().ok());
                    list.item_style = attr(attrs, "text:style-override").map(|s| s.into_owned());
                }
            }
            Token::Start {
                name: name @ ("text:p" | "text:h"),
                attrs,
                self_closing,
            } => {
                let heading = (name == "text:h").then(|| {
                    let level = attr(attrs, "text:outline-level")
                        .and_then(|l| l.parse().ok())
                        .unwrap_or(1u8);
                    level.clamp(1, 6)
                });
                let p = Paragraph {
                    heading,
                    style: attr(attrs, "text:style-name").map(|s| s.into_owned()),
                    pieces: Vec::new(),
                    space: true,
                };
                formats.clear();
                // A plain paragraph's style can make all of it bold or
                // italic; a heading's, quote's or table header's look is
                // its kind.
                if let (None, Some(style), false) = (p.heading, &p.style, header_rows) {
                    if styles.kind(style).is_none() {
                        let props = styles.props(style);
                        formats.push(Format {
                            bold: props.bold.unwrap_or(false),
                            italic: props.italic.unwrap_or(false),
                            code: props.code.unwrap_or(false),
                        });
                    }
                }
                if self_closing {
                    end_paragraph(
                        p,
                        styles,
                        &mut slide_lists,
                        &mut lists,
                        &mut table,
                        &mut out,
                    );
                } else {
                    paragraph = Some(p);
                }
            }
            Token::End("text:p" | "text:h") => {
                match paragraph.take() {
                    Some(p) if in_title => {
                        if !title.is_empty() && !p.pieces.is_empty() {
                            title.push(Piece::Break { link: None });
                        }
                        title.extend(p.pieces);
                    }
                    Some(p) => end_paragraph(
                        p,
                        styles,
                        &mut slide_lists,
                        &mut lists,
                        &mut table,
                        &mut out,
                    ),
                    None => {}
                }
                formats.clear();
            }
            Token::Start {
                name: "text:span",
                attrs,
                self_closing: false,
            } => {
                let props = attr(attrs, "text:style-name")
                    .map(|s| styles.props(&s))
                    .unwrap_or_default();
                formats.push(Format {
                    bold: props.bold.unwrap_or(format.bold),
                    italic: props.italic.unwrap_or(format.italic),
                    code: props.code.unwrap_or(format.code),
                });
            }
            Token::End("text:span") => {
                formats.pop();
            }
            Token::Start {
                name: "text:a" | "draw:a",
                attrs,
                self_closing: false,
            } => {
                let url = attr(attrs, "xlink:href").unwrap_or_default().into_owned();
                let title = attr(attrs, "office:title").unwrap_or_default().into_owned();
                link = Some((url, title));
            }
            Token::End("text:a" | "draw:a") => link = None,
            Token::Start {
                name: "text:s",
                attrs,
                ..
            } => {
                if let Some(p) = &mut paragraph {
                    let count = attr(attrs, "text:c")
                        .and_then(|c| c.parse().ok())
                        .unwrap_or(1usize);
                    p.pieces
                        .push(text(&" ".repeat(count.min(1 << 16)), format, link.clone()));
                    p.space = false;
                }
            }
            Token::Start {
                name: "text:tab", ..
            } => {
                if let Some(p) = &mut paragraph {
                    p.pieces.push(text("\t", format, link.clone()));
                    p.space = false;
                }
            }
            Token::Start {
                name: "text:line-break",
                ..
            } => {
                if let Some(p) = &mut paragraph {
                    p.pieces.push(Piece::Break { link: link.clone() });
                    p.space = true;
                }
            }
            Token::Text(t) => {
                if let Some(p) = &mut paragraph {
                    // ODF collapses white space runs to one space.
                    let mut collapsed = String::with_capacity(t.len());
                    for c in t.chars() {
                        if matches!(c, ' ' | '\t' | '\n' | '\r') {
                            if !p.space {
                                collapsed.push(' ');
                                p.space = true;
                            }
                        } else {
                            collapsed.push(c);
                            p.space = false;
                        }
                    }
                    if !collapsed.is_empty() {
                        p.pieces.push(text(&collapsed, format, link.clone()));
                    }
                }
            }
            _ => {}
        }
    }
    blocks.extend(out.finish(limits)?);
    Ok(blocks)
}

fn text(text: &str, format: Format, link: Option<Link>) -> Piece {
    Piece::Text {
        text: text.to_owned(),
        bold: format.bold,
        italic: format.italic,
        code: format.code,
        link,
    }
}

/// How many equal cells one of a table is: at least one, or its text would run into
/// the next.
fn repeated(attrs: &str) -> usize {
    let cells = attr(attrs, "table:number-columns-repeated").and_then(|n| n.parse().ok());
    cells.unwrap_or(1usize).clamp(1, 1000)
}

/// Covered cells: how many of them by the one before, and how many by one above.
fn cover(table: &mut TableReader, cells: (usize, usize), limits: &Limits) -> Result<()> {
    table.cover(TableBuilder::covered, cells.0, limits)?;
    table.cover(TableBuilder::below, cells.1, limits)
}

fn end_paragraph(
    p: Paragraph,
    styles: &Styles,
    slide_lists: &mut Option<Lists>,
    lists: &mut [List],
    table: &mut TableReader,
    out: &mut Builder,
) {
    if table.depth > 0 {
        let side = p.style.as_deref().and_then(|style| styles.side(style));
        table.paragraph(p.pieces, side);
        return;
    }
    if let (Some(slide_lists), true) = (&mut *slide_lists, lists.is_empty()) {
        slide_lists.end(out);
        out.text(p.pieces);
        return;
    }
    let named = p.style.as_deref().and_then(|s| styles.kind(s));
    if named == Some(Named::Paragraph(Kind::Code)) && lists.is_empty() && !pictured(&p.pieces) {
        out.code(code_line(p.pieces));
        return;
    }
    let content = inlines(p.pieces);
    if let Some(list) = lists.last_mut() {
        if list.item_started {
            if !content.is_empty() {
                out.item_paragraph(content);
            }
            return;
        }
        list.item_started = true;
        let (bullet, start) = list
            .item_style
            .as_ref()
            .or(list.style.as_ref())
            .and_then(|s| styles.lists.get(&(s.clone(), list.depth)).copied())
            .unwrap_or((true, 1));
        let start = (!bullet).then_some(list.restart.unwrap_or(start));
        match slide_lists {
            Some(slide_lists) => slide_lists.item(list.depth - 1, start, content, out),
            None => out.list_item(list.depth - 1, &list.id, start, content),
        }
        return;
    }
    if content.is_empty() {
        if named == Some(Named::Rule) || p.style.as_deref().is_some_and(|s| styles.bordered(s)) {
            out.block(Block::ThematicBreak);
        }
        return;
    }
    let heading = p.heading.or(match named {
        Some(Named::Paragraph(Kind::Heading(level))) => Some(level),
        _ => None,
    });
    match (heading, named) {
        (Some(level), _) => out.block(Block::Heading { level, content }),
        (None, Some(Named::Paragraph(Kind::Quote))) => out.quote(content),
        _ => out.block(Block::Paragraph(content)),
    }
}

#[cfg(test)]
mod tests {
    use primateria_core::{Inline, Limits, Table};

    use super::*;

    /// The blocks of a text document whose body is `body`.
    fn read(body: &str) -> Vec<Block> {
        read_with(body, &Styles::default(), &Limits::default()).unwrap()
    }

    fn read_with(body: &str, styles: &Styles, limits: &Limits) -> Result<Vec<Block>> {
        let xml = format!("<office:body><office:text>{body}</office:text></office:body>");
        let empty = crate::zip::write::<&str>(&[]).unwrap();
        let mut package = Package::open(&empty, limits).unwrap();
        walk(xml.as_bytes(), styles, "office:text", limits, &mut package)
    }

    /// The text of the cells of a table with these rows.
    fn rows(rows: &[&str]) -> Vec<Vec<String>> {
        let rows: String = rows
            .iter()
            .map(|row| format!("<table:table-row>{row}</table:table-row>"))
            .collect();
        let text = |cell: &Vec<Inline>| match cell.as_slice() {
            [] => String::new(),
            [Inline::Text(text)] => text.clone(),
            other => panic!("{other:?}"),
        };
        match read(&format!("<table:table>{rows}</table:table>")).as_slice() {
            [Block::Table(Table { rows, .. })] => rows
                .iter()
                .map(|row| row.iter().map(text).collect())
                .collect(),
            other => panic!("{other:?}"),
        }
    }

    fn cell(text: &str) -> String {
        format!("<table:table-cell><text:p>{text}</text:p></table:table-cell>")
    }

    /// A cell `span` columns wide, holding `content`, and without its covered ones.
    fn wide(span: u32, content: &str) -> String {
        format!(
            r#"<table:table-cell table:number-columns-spanned="{span}">{content}</table:table-cell>"#
        )
    }

    /// A covered cell, repeated `times`, holding `content`.
    fn covered(times: u32, content: &str) -> String {
        format!(
            r#"<table:covered-table-cell table:number-columns-repeated="{times}">{content}</table:covered-table-cell>"#
        )
    }

    #[test]
    fn covered_cells_repeat_and_keep_their_text() {
        let repeated = r#"<table:covered-table-cell table:number-columns-repeated="2"/>"#;
        let hidden = "<table:covered-table-cell><text:p>hidden</text:p></table:covered-table-cell>";
        assert_eq!(
            rows(&[
                &(cell("a") + repeated + &cell("b")),
                &(cell("c") + hidden + &cell("d") + &cell("e")),
            ]),
            [["a", "", "", "b"], ["c", "hidden", "d", "e"]]
        );
    }

    #[test]
    fn a_repeated_cell_is_as_many() {
        let times = |n: &str, cell: &str| {
            let repeated = format!(r#"<table:table-cell table:number-columns-repeated="{n}""#);
            cell.replacen("<table:table-cell", &repeated, 1)
        };
        let (a, b) = (cell("a"), cell("b"));
        let first = a.clone() + &times("2", "<table:table-cell/>") + &b;
        let second = a.clone() + &times("2", &cell("same")) + &b;
        assert_eq!(
            rows(&[&first, &second]),
            [["a", "", "", "b"], ["a", "same", "same", "b"]]
        );
        for (n, cells) in [("0", 2), ("x", 2), ("5000", 1001)] {
            assert_eq!(rows(&[&(times(n, &a) + &b)])[0].len(), cells, "{n}");
        }
        // The cells of a table inside do not repeat it.
        let row = |cell: &str| {
            format!("<table:table><table:table-row>{cell}</table:table-row></table:table>")
        };
        let nested = format!(
            "<table:table-cell>{}</table:table-cell>",
            row(&times("3", &a))
        );
        assert_eq!(rows(&[&(nested + &b)]), [["a", "b"]]);
        // What it says counts, or a small file could fill the memory.
        let long = row(&times("1000", &cell(&"x".repeat(50))));
        let limits = Limits {
            max_data_nodes: 40_000,
            ..Limits::default()
        };
        let read = |body: &str| read_with(body, &Styles::default(), &limits);
        assert!(matches!(
            read(&long),
            Err(Error::LimitExceeded("data nodes"))
        ));
        assert!(read(&row(&times("1000", &cell("x")))).is_ok());
    }

    #[test]
    fn columns_keep_their_alignment() {
        let mut styles = Styles::default();
        let style = |name: &str, parent: &str, props: &str| {
            format!(
                r#"<style:style style:name="{name}" style:parent-style-name="{parent}">
                <style:paragraph-properties {props}/></style:style>"#
            )
        };
        let xml = [
            style("C", "", r#"fo:text-align="center""#),
            style("Child", "C", ""),
            style("Both", "C", r#"fo:text-align="justify""#),
            style("End", "", r#"fo:text-align="end""#),
            style("Loop", "Loop", ""),
        ];
        styles
            .read(format!("<x>{}</x>", xml.concat()).as_bytes())
            .unwrap();
        let names = ["End", "Child", "Both", "Loop", "C"];
        let cell = |style| {
            format!(
                r#"<table:table-cell><text:p text:style-name="{style}">x</text:p></table:table-cell>"#
            )
        };
        let row = names.map(cell).concat();
        let body = format!("<table:table><table:table-row>{row}</table:table-row></table:table>");
        match read_with(&body, &styles, &Limits::default())
            .unwrap()
            .as_slice()
        {
            [Block::Table(table)] => assert_eq!(
                table.align,
                [
                    Some(Align::Right),
                    Some(Align::Center),
                    None,
                    None,
                    Some(Align::Center)
                ]
            ),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_self_closing_cell_is_a_cell() {
        let row = cell("a") + "<table:table-cell/>" + &cell("b");
        assert_eq!(rows(&[&row]), [["a", "", "b"]]);
    }

    #[test]
    fn odd_repeats() {
        // The second row keeps more columns apart than any first one may have.
        let apart = cell("z").repeat(6000);
        let columns = |first: String| rows(&[&(first + &cell("z")), &apart])[0].len();
        assert_eq!(columns(covered(5000, "")), 1001);
        // Text stays in a column of its own even where the count says none.
        assert_eq!(columns(covered(0, "<text:p>t</text:p>")), 2);
    }

    #[test]
    fn a_covered_cell_of_a_nested_table_is_not_the_outer_one() {
        let inner = format!(
            "<table:table><table:table-row>{}{}</table:table-row></table:table>",
            cell("in"),
            covered(5, "<text:p/>")
        );
        let row = cell("x") + &covered(2, &inner) + &cell("y");
        assert_eq!(rows(&[&row, &cell("z").repeat(9)])[0], ["x", "in", "", "y"]);
    }

    #[test]
    fn columns_that_no_row_keeps_apart_are_one() {
        // The border between two columns is a little off in the first row.
        let (item, value) = (cell("Item"), wide(2, "<text:p>Value</text:p>"));
        let (bolt, nut) = (
            wide(2, "<text:p>Bolt</text:p>"),
            wide(2, "<text:p>Nut</text:p>"),
        );
        let across = "<table:covered-table-cell/>";
        assert_eq!(
            rows(&[
                &(item.clone() + &value + across),
                &(bolt.clone() + across + &cell("4")),
                &(nut + across + &cell("9")),
            ]),
            [["Item", "Value"], ["Bolt", "4"], ["Nut", "9"]]
        );
        // A table inside a merged cell has cells of another width.
        let inner = format!(
            "<table:table><table:table-row>{}</table:table-row></table:table>",
            cell("in")
        );
        assert_eq!(
            rows(&[
                &(bolt + across + &cell("4")),
                &(item + &wide(2, &inner) + across),
            ]),
            [["Bolt", "4"], ["Item", "in"]]
        );
    }

    #[test]
    fn a_cell_covered_from_above_keeps_its_column() {
        // `C` is not under `D`, which the rows below still have.
        let (x, y) = (wide(2, "<text:p>x</text:p>"), wide(2, "<text:p>y</text:p>"));
        let top = x + "<table:covered-table-cell/>" + &cell("D");
        let bottom = cell("w") + &cell("C") + "<table:covered-table-cell/>";
        assert_eq!(rows(&[&top, &bottom]), [["x", "", "D"], ["w", "C", ""]]);
        // The cells that `y` and `D` cover, as one element and as two.
        let one = y.clone() + &covered(2, "");
        let two = y + &covered(1, "").repeat(2);
        assert_eq!(
            rows(&[&top, &one, &two, &bottom]),
            [["x", "", "D"], ["y", "", ""], ["y", "", ""], ["w", "C", ""]]
        );
    }

    #[test]
    fn a_span_ends_with_its_row() {
        // The covered cell of the first row is missing; the one below is not it.
        let below = covered(1, "") + &cell("x");
        assert_eq!(
            rows(&[&wide(2, "<text:p>A</text:p>"), &below]),
            [vec!["A"], vec!["", "x"]]
        );
    }

    #[test]
    fn a_table_of_covered_cells_only_is_no_table() {
        let only = "<table:table><table:table-row><table:covered-table-cell/></table:table-row></table:table>";
        assert_eq!(read(only), []);
    }

    #[test]
    fn an_item_style_override_numbers_that_item() {
        // As LibreOffice writes it: the list has no style of its own.
        let content = br#"<office:document-content><office:automatic-styles>
<text:list-style style:name="L1"><text:list-level-style-number text:level="1" style:num-format="1" text:start-value="4"/></text:list-style>
</office:automatic-styles><office:body><office:text>
<text:list><text:list-item text:style-override="L1"><text:p>four</text:p></text:list-item></text:list>
</office:text></office:body></office:document-content>"#;
        let mut styles = Styles::default();
        styles.read(content).unwrap();
        let empty = crate::zip::write::<&str>(&[]).unwrap();
        let limits = Limits::default();
        let mut package = Package::open(&empty, &limits).unwrap();
        assert_eq!(
            walk(
                content,
                &styles,
                "office:text",
                &Limits::default(),
                &mut package
            )
            .unwrap(),
            [Block::List {
                start: Some(4),
                tight: true,
                items: vec![vec![Block::Paragraph(vec![Inline::Text("four".into())])]],
            }]
        );
    }
}
