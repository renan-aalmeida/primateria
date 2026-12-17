//! DOCX documents (ECMA-376 WordprocessingML) into the document IR.

use std::collections::HashMap;

use primateria_core::{Block, DecodeContext, Decoder, Document, Error, Inline, Object, Result};

use crate::xml::{attr, Token, Tokens};
use crate::zip::Archive;

/// Decodes the main document's text: paragraphs; headings by style (the
/// style's name, `heading 1` to `heading 6` or `Title`, so localised style
/// ids work); numbered and bulleted paragraphs as nested lists (ordered unless
/// the level's format is `bullet`); bold and italic runs; hyperlinks to
/// external targets; line breaks and tabs. A table row becomes one paragraph
/// with its cells joined by ` | `. Left out: headers, footers, footnotes,
/// comments, text boxes and drawings, deleted text and field codes (their
/// displayed results stay).
///
/// Errors: `Corrupt("ooxml: ...")`/`Corrupt("zip: ...")` for a damaged
/// package; core's `check_data_depth` for list nesting.
#[derive(Debug, Default, Clone, Copy)]
pub struct DocxDecoder;

impl Decoder for DocxDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let archive = Archive::open(input)?;
        let document = archive
            .read("word/document.xml", limits)?
            .ok_or(Error::Corrupt("docx: no word/document.xml"))?;
        let links = match archive.read("word/_rels/document.xml.rels", limits)? {
            Some(bytes) => hyperlinks(&bytes)?,
            None => HashMap::new(),
        };
        let headings = match archive.read("word/styles.xml", limits)? {
            Some(bytes) => heading_styles(&bytes)?,
            None => HashMap::new(),
        };
        let numbering = match archive.read("word/numbering.xml", limits)? {
            Some(bytes) => numbering(&bytes)?,
            None => Numbering::default(),
        };
        let mut builder = Builder::default();
        walk(&document, &links, &headings, &numbering, &mut builder)?;
        builder.close_lists();
        let depth = builder.max_depth + 1;
        limits.check_data_depth(depth)?;
        Ok(Object::Document(Document {
            blocks: builder.blocks,
        }))
    }
}

/// External hyperlink targets by relationship id.
fn hyperlinks(bytes: &[u8]) -> Result<HashMap<String, String>> {
    let mut tokens = Tokens::new(bytes)?;
    let mut links = HashMap::new();
    while let Some(token) = tokens.next_token()? {
        if let Token::Start {
            name: "Relationship",
            attrs,
            ..
        } = token
        {
            let external = attr(attrs, "TargetMode").is_some_and(|mode| mode == "External");
            if let (true, Some(id), Some(target)) =
                (external, attr(attrs, "Id"), attr(attrs, "Target"))
            {
                links.insert(id.into_owned(), target.into_owned());
            }
        }
    }
    Ok(links)
}

/// Heading level by paragraph style id, from each style's (English) name.
fn heading_styles(bytes: &[u8]) -> Result<HashMap<String, u8>> {
    let mut tokens = Tokens::new(bytes)?;
    let (mut headings, mut current) = (HashMap::new(), None);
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
                let name = name.to_ascii_lowercase();
                let level = match name.strip_prefix("heading ") {
                    Some(n) => n.parse().ok().filter(|n| (1..=6).contains(n)),
                    None => (name == "title").then_some(1),
                };
                if let Some(level) = level {
                    headings.insert(id.clone(), level);
                }
            }
            _ => {}
        }
    }
    Ok(headings)
}

/// List formats: numId → abstractNumId, and (abstractNumId, level) → (is
/// bullet, start).
#[derive(Default)]
struct Numbering {
    nums: HashMap<String, String>,
    levels: HashMap<(String, String), (bool, u64)>,
}

impl Numbering {
    /// `None` for a bullet level, else the first number.
    fn start(&self, num: &str, level: &str) -> Option<u64> {
        let abstract_id = self.nums.get(num)?;
        match self.levels.get(&(abstract_id.clone(), level.to_owned())) {
            Some(&(false, start)) => Some(start),
            Some(&(true, _)) => None,
            None => None,
        }
    }
}

fn numbering(bytes: &[u8]) -> Result<Numbering> {
    let mut tokens = Tokens::new(bytes)?;
    let mut numbering = Numbering::default();
    let (mut abstract_id, mut level, mut num) = (None::<String>, None::<String>, None::<String>);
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

/// A piece of paragraph text with its formatting.
enum Piece {
    Text {
        text: String,
        bold: bool,
        italic: bool,
        link: Option<String>,
    },
    Break {
        link: Option<String>,
    },
}

#[derive(Default)]
struct Paragraph {
    style: Option<String>,
    num: Option<String>,
    level: Option<String>,
    pieces: Vec<Piece>,
}

/// An open list: its level, numbering id, first number and items.
type OpenList = (u32, String, Option<u64>, Vec<Vec<Block>>);

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    /// Open lists, outermost first.
    lists: Vec<OpenList>,
    /// Items so far per (numbering id, level): Word keeps counting a list
    /// across the paragraphs that interrupt it.
    counters: HashMap<(String, u32), u64>,
    max_depth: u32,
}

impl Builder {
    fn block(&mut self, block: Block) {
        self.close_lists();
        self.blocks.push(block);
    }

    fn list_item(&mut self, level: u32, num: &str, start: Option<u64>, content: Vec<Inline>) {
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

    fn close_lists(&mut self) {
        while !self.lists.is_empty() {
            self.close_one();
        }
    }
}

/// Elements whose content is not body text.
const SKIP: [&str; 9] = [
    "w:instrText",
    "w:delText",
    "w:drawing",
    "w:pict",
    "w:object",
    "mc:AlternateContent",
    "w:footnoteReference",
    "w:commentReference",
    "w:rPrChange",
];

fn walk(
    bytes: &[u8],
    links: &HashMap<String, String>,
    headings: &HashMap<String, u8>,
    numbering: &Numbering,
    out: &mut Builder,
) -> Result<()> {
    let mut tokens = Tokens::new(bytes)?;
    let mut paragraph: Option<Paragraph> = None;
    let (mut bold, mut italic, mut in_run_props, mut in_text) = (false, false, false, false);
    let mut link: Option<String> = None;
    let mut skip_depth = 0u32;
    // Table nesting, and the current row's cells while in a table.
    let (mut table_depth, mut row, mut cell): (u32, Vec<Vec<Piece>>, Vec<Piece>) =
        (0, Vec::new(), Vec::new());
    while let Some(token) = tokens.next_token()? {
        if skip_depth > 0 {
            match token {
                Token::Start {
                    name,
                    self_closing: false,
                    ..
                } if SKIP.contains(&name) => skip_depth += 1,
                Token::End(name) if SKIP.contains(&name) => skip_depth -= 1,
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
            Token::Start { name: "w:tbl", .. } => table_depth += 1,
            Token::End("w:tbl") => table_depth = table_depth.saturating_sub(1),
            Token::End("w:tc") if table_depth == 1 => row.push(std::mem::take(&mut cell)),
            Token::End("w:tr") if table_depth == 1 => {
                let mut pieces = Vec::new();
                for (i, cell) in std::mem::take(&mut row).into_iter().enumerate() {
                    if i > 0 {
                        pieces.push(Piece::Text {
                            text: " | ".into(),
                            bold: false,
                            italic: false,
                            link: None,
                        });
                    }
                    pieces.extend(cell);
                }
                let content = inlines(pieces);
                if !content.is_empty() {
                    out.block(Block::Paragraph(content));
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
                if table_depth > 0 {
                    if !cell.is_empty() && !p.pieces.is_empty() {
                        cell.push(Piece::Text {
                            text: " ".into(),
                            bold: false,
                            italic: false,
                            link: None,
                        });
                    }
                    cell.extend(p.pieces);
                    continue;
                }
                let content = inlines(p.pieces);
                let heading = p.style.as_ref().and_then(|s| headings.get(s));
                if let (Some(num), None) = (&p.num, heading) {
                    if num != "0" {
                        let level = p.level.as_deref().unwrap_or("0");
                        let start = numbering.start(num, level);
                        out.list_item(level.parse().unwrap_or(0), num, start, content);
                        continue;
                    }
                }
                if content.is_empty() {
                    continue;
                }
                match heading {
                    Some(&level) => out.block(Block::Heading { level, content }),
                    None => out.block(Block::Paragraph(content)),
                }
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
            } => {
                link = attr(attrs, "r:id").and_then(|id| links.get(id.as_ref()).cloned());
            }
            Token::End("w:hyperlink") => link = None,
            Token::Start { name: "w:r", .. } => (bold, italic) = (false, false),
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

/// Pieces into inlines: adjacent pieces with the same formatting merge, bold
/// wraps italic, a link wraps its pieces; trailing breaks and spaces go.
fn inlines(pieces: Vec<Piece>) -> Vec<Inline> {
    let mut out: Vec<(Option<String>, Vec<Inline>)> = Vec::new();
    let mut last_format = None;
    for piece in pieces {
        let (link, inline, format) = match piece {
            Piece::Text {
                text,
                bold,
                italic,
                link,
            } => {
                let format = (bold, italic);
                (link, Inline::Text(text), Some(format))
            }
            Piece::Break { link } => (link, Inline::HardBreak, None),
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
            (Inline::Text(text), Some((bold, italic))) => {
                let mut inline = Inline::Text(text);
                if italic {
                    inline = Inline::Emphasis(vec![inline]);
                }
                if bold {
                    inline = Inline::Strong(vec![inline]);
                }
                group.push(inline);
                last_format = Some((bold, italic));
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
            Some(url) => vec![Inline::Link {
                url,
                title: String::new(),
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

/// The text inside a run's `Text`, `Emphasis(Text)` or `Strong(..)` wrapper.
fn innermost_text(inline: &mut Inline) -> Option<&mut String> {
    match inline {
        Inline::Text(text) => Some(text),
        Inline::Emphasis(inner) | Inline::Strong(inner) => innermost_text(inner.last_mut()?),
        _ => None,
    }
}
