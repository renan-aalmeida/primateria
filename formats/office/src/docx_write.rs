//! The document IR to a DOCX package Word, LibreOffice and pandoc open.

use primateria_core::table::parts;
use primateria_core::{Align, Block, EncodeOptions, Encoder, Error, Inline, Object, Result, Table};

use crate::media::{inches, is_data, plain_text, Media, Size, KINDS};
use crate::xml::escape;
use crate::zip;

/// Writes a Word document with the styles the decoder reads back: headings as
/// `heading 1`–`6`, quotes as `Quote`, code blocks as `Source Code`, inline code as
/// `Verbatim Char`, the names pandoc uses too. Lists are Word numbering (bullets,
/// or decimals from the list's start), one numbering per list so each restarts; a
/// link's title becomes its tooltip; a thematic break is an empty paragraph with a
/// bottom border. A table is a Word table in pandoc's `Table` style, full width
/// with equal columns and a grid, with its merged cells and the alignment of its
/// columns; a header row repeats on each page and is bold through the style. Two
/// tables in a row get an empty paragraph between them, which Word would otherwise
/// merge, and so does a table that ends the document. A picture in a `data:` URL is
/// kept as it is if it is PNG, JPEG, GIF, EMF or WMF, at the size the document
/// says, or else 96 pixels an inch, or smaller to fit the page, and is only its alt
/// text otherwise. An image elsewhere becomes a link to its URL showing its alt
/// text, as images are not fetched.
///
/// Errors: `WouldLoseData` for a control character XML cannot hold, or
/// lists nested deeper than Word's nine levels.
#[derive(Debug, Default, Clone, Copy)]
pub struct DocxEncoder;

const CONTROL: Error = Error::WouldLoseData("docx: control character in text");
const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
/// What pictures are written with, besides `W`.
const DRAWING: &str = r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#;
const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

impl Encoder for DocxEncoder {
    fn encode(&self, obj: &Object<'_>, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let mut writer = Writer {
            columns: 1,
            ..Writer::default()
        };
        writer.blocks(&obj.document()?.blocks, &Context::default())?;
        if writer.body.is_empty() || writer.last_was_table {
            writer.body.push_str("<w:p/>");
        }
        let document = format!(
            "{DECL}<w:document {W} {DRAWING}><w:body>{}</w:body></w:document>",
            writer.body
        );
        let mut rels = format!(
            "{DECL}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
             <Relationship Id=\"rId1\" Type=\"{REL}/styles\" Target=\"styles.xml\"/>\
             <Relationship Id=\"rId2\" Type=\"{REL}/numbering\" Target=\"numbering.xml\"/>"
        );
        for (i, url) in writer.links.iter().enumerate() {
            rels.push_str(&format!(
                "<Relationship Id=\"rId{}\" Type=\"{REL}/hyperlink\" Target=\"",
                i + 3
            ));
            escape(&mut rels, url).then_some(()).ok_or(CONTROL)?;
            rels.push_str("\" TargetMode=\"External\"/>");
        }
        let mut types = CONTENT_TYPES.to_owned();
        for kind in KINDS {
            if let Some(file) = writer.media.files.iter().find(|file| file.kind == kind) {
                let extension = file.name.rsplit('.').next().unwrap_or_default();
                types.push_str(&format!(
                    "<Default Extension=\"{extension}\" ContentType=\"image/{kind}\"/>"
                ));
            }
        }
        types.push_str("</Types>");
        for file in &writer.media.files {
            let name = &file.name;
            rels.push_str(&format!(
                "<Relationship Id=\"image{name}\" Type=\"{REL}/image\" Target=\"media/image{name}\"/>"
            ));
        }
        rels.push_str("</Relationships>");
        let mut parts = vec![
            ("[Content_Types].xml".to_owned(), types.into_bytes()),
            ("_rels/.rels".to_owned(), ROOT_RELS.as_bytes().to_vec()),
            ("word/document.xml".to_owned(), document.into_bytes()),
            ("word/_rels/document.xml.rels".to_owned(), rels.into_bytes()),
            ("word/styles.xml".to_owned(), styles().into_bytes()),
            (
                "word/numbering.xml".to_owned(),
                numbering(&writer.lists).into_bytes(),
            ),
        ];
        for file in writer.media.files {
            parts.push((format!("word/media/image{}", file.name), file.bytes));
        }
        zip::write(&parts)
    }
}

const CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
<Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
<Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>";

const ROOT_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
</Relationships>";

fn styles() -> String {
    let mut out = format!(
        "{DECL}<w:styles {W}><w:docDefaults><w:rPrDefault><w:rPr>\
         <w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:eastAsia=\"Calibri\" w:cs=\"Calibri\"/>\
         <w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/></w:rPr></w:rPrDefault>\
         <w:pPrDefault><w:pPr><w:spacing w:after=\"160\" w:line=\"259\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>\
         <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>"
    );
    // Half-points, as Word's own headings.
    for (level, size) in (1..=6).zip([32, 26, 24, 22, 22, 22]) {
        out.push_str(&format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"Heading{level}\"><w:name w:val=\"heading {level}\"/>\
             <w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/>\
             <w:pPr><w:keepNext/><w:spacing w:before=\"240\" w:after=\"80\"/><w:outlineLvl w:val=\"{}\"/></w:pPr>\
             <w:rPr><w:b/><w:sz w:val=\"{size}\"/><w:szCs w:val=\"{size}\"/></w:rPr></w:style>",
            level - 1
        ));
    }
    out.push_str(
        "<w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/><w:basedOn w:val=\"Normal\"/>\
         <w:qFormat/><w:pPr><w:ind w:left=\"720\" w:right=\"720\"/></w:pPr><w:rPr><w:i/></w:rPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"SourceCode\"><w:name w:val=\"Source Code\"/><w:basedOn w:val=\"Normal\"/>\
         <w:pPr><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr>\
         <w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\"/><w:sz w:val=\"20\"/></w:rPr></w:style>\
         <w:style w:type=\"character\" w:styleId=\"VerbatimChar\"><w:name w:val=\"Verbatim Char\"/>\
         <w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\"/><w:sz w:val=\"20\"/></w:rPr></w:style>\
         <w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/>\
         <w:rPr><w:color w:val=\"0563C1\"/><w:u w:val=\"single\"/></w:rPr></w:style>\
         <w:style w:type=\"table\" w:styleId=\"Table\"><w:name w:val=\"Table\"/>\
         <w:pPr><w:spacing w:after=\"0\"/></w:pPr><w:tblPr><w:tblBorders>\
         <w:top w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/><w:left w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
         <w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/><w:right w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
         <w:insideH w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/><w:insideV w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>\
         </w:tblBorders><w:tblCellMar><w:left w:w=\"108\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr>\
         <w:tblStylePr w:type=\"firstRow\"><w:rPr><w:b/></w:rPr></w:tblStylePr></w:style></w:styles>",
    );
    out
}

/// Word's limit on list levels.
pub(crate) const LEVELS: u32 = 9;

/// One numbering per list, in `numId` order: its first number, or `None`
/// for bullets, and the level it is used at.
fn numbering(lists: &[(Option<u64>, u32)]) -> String {
    let mut out = format!("{DECL}<w:numbering {W}>");
    for (id, bullet) in [(0, true), (1, false)] {
        out.push_str(&format!(
            "<w:abstractNum w:abstractNumId=\"{id}\"><w:multiLevelType w:val=\"multilevel\"/>"
        ));
        for level in 0..LEVELS {
            let (format, text) = if bullet {
                ("bullet", ["•", "◦", "▪"][level as usize % 3].to_owned())
            } else {
                ("decimal", format!("%{}.", level + 1))
            };
            out.push_str(&format!(
                "<w:lvl w:ilvl=\"{level}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{format}\"/>\
                 <w:lvlText w:val=\"{text}\"/><w:lvlJc w:val=\"left\"/>\
                 <w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>",
                720 * (level + 1)
            ));
        }
        out.push_str("</w:abstractNum>");
    }
    for (i, (start, level)) in lists.iter().enumerate() {
        let abstract_id = u8::from(start.is_some());
        out.push_str(&format!(
            "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{abstract_id}\"/>",
            i + 1
        ));
        // An override restarts the count, which Word otherwise carries
        // across numberings of one abstract numbering.
        if let Some(start) = start {
            out.push_str(&format!(
                "<w:lvlOverride w:ilvl=\"{level}\"><w:startOverride w:val=\"{start}\"/></w:lvlOverride>"
            ));
        }
        out.push_str("</w:num>");
    }
    out.push_str("</w:numbering>");
    out
}

/// Where a block sits: inside a quote, or inside a list item at `depth`.
#[derive(Default, Clone, Copy)]
pub(crate) struct Context {
    pub(crate) quote: bool,
    pub(crate) depth: Option<u32>,
}

impl Context {
    /// The inches a line has, of a letter page's 6.5, where a table's row has
    /// `columns`. A cell has margins.
    pub(crate) fn room(&self, columns: usize) -> f64 {
        let indent = 0.5 * f64::from(self.depth.map_or(0, |depth| depth + 1));
        let quote = if self.quote { 1.0 } else { 0.0 };
        let room = match columns {
            1 => 6.5 - indent - quote,
            columns => 6.5 / columns as f64 - 0.15,
        };
        room.max(0.1)
    }
}

/// Run formatting.
#[derive(Default, Clone, Copy)]
struct Format {
    bold: bool,
    italic: bool,
    code: bool,
    link: bool,
}

#[derive(Default)]
struct Writer {
    body: String,
    /// Hyperlink targets, relationship `rId{i + 3}`.
    links: Vec<String>,
    lists: Vec<(Option<u64>, u32)>,
    /// The last thing written is a table.
    last_was_table: bool,
    media: Media,
    /// How often a picture was shown.
    pictures: usize,
    /// Inches a line has in the paragraph being written, and how many cells of a
    /// table's row share them.
    room: f64,
    columns: usize,
}

impl Writer {
    fn blocks(&mut self, blocks: &[Block], context: &Context) -> Result<()> {
        for block in blocks {
            self.block(block, context, None)?;
        }
        Ok(())
    }

    /// `number`: this paragraph starts a list item (numbering id, level).
    fn block(
        &mut self,
        block: &Block,
        context: &Context,
        number: Option<(usize, u32)>,
    ) -> Result<()> {
        match block {
            Block::Paragraph(content) => {
                self.paragraph(paragraph_style(context), context, number, content)
            }
            Block::Heading { level, content } => {
                let style = format!("Heading{}", level.clamp(&1, &6));
                self.paragraph(Some(&style), context, number, content)
            }
            Block::ThematicBreak => {
                self.open_paragraph(None, context, number);
                self.body.push_str("<w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"auto\"/></w:pBdr></w:pPr></w:p>");
                Ok(())
            }
            Block::Code { text, .. } => {
                self.open_paragraph(Some("SourceCode"), context, number);
                self.body.push_str("</w:pPr>");
                self.text_runs(text, Format::default())?;
                self.body.push_str("</w:p>");
                Ok(())
            }
            Block::Quote(blocks) => {
                let inner = Context {
                    quote: true,
                    ..*context
                };
                let mut blocks = blocks.iter();
                if let Some(first) = blocks.next() {
                    self.block(first, &inner, number)?;
                } else if let Some(number) = number {
                    self.paragraph(Some("Quote"), &inner, Some(number), &[])?;
                }
                for block in blocks {
                    self.block(block, &inner, None)?;
                }
                Ok(())
            }
            Block::List { start, items, .. } => {
                let level = context.depth.map_or(0, |depth| depth + 1);
                if level >= LEVELS {
                    return Err(Error::WouldLoseData(
                        "docx: lists nest deeper than nine levels",
                    ));
                }
                self.lists.push((*start, level));
                let id = self.lists.len();
                let inner = Context {
                    depth: Some(level),
                    ..*context
                };
                for item in items {
                    let mut item = item.iter();
                    match item.next() {
                        Some(first) => self.block(first, &inner, Some((id, level)))?,
                        None => self.paragraph(
                            paragraph_style(context),
                            &inner,
                            Some((id, level)),
                            &[],
                        )?,
                    }
                    for block in item {
                        self.block(block, &inner, None)?;
                    }
                }
                Ok(())
            }
            Block::Table(table) => self.table(table),
            _ => Err(Error::UnsupportedFeature("docx: unknown block")),
        }
    }

    fn table(&mut self, table: &Table) -> Result<()> {
        let columns = table.columns();
        if columns == 0 {
            return Ok(());
        }
        if columns > 63 {
            // Word says that such a file is damaged.
            return Err(Error::WouldLoseData(
                "docx: a table in Word has 63 columns at most",
            ));
        }
        if self.last_was_table {
            self.body.push_str("<w:p/>");
        }
        // Twips: a letter page's 6.5 inch text width, shared out.
        let width = 9360 / columns;
        let (first, val) = if table.header {
            (1, "0020")
        } else {
            (0, "0000")
        };
        self.body.push_str(&format!(
            "<w:tbl><w:tblPr><w:tblStyle w:val=\"Table\"/><w:tblW w:type=\"pct\" w:w=\"5000\"/>\
             <w:tblLook w:firstRow=\"{first}\" w:lastRow=\"0\" w:firstColumn=\"0\" w:lastColumn=\"0\" \
             w:noHBand=\"0\" w:noVBand=\"0\" w:val=\"{val}\"/></w:tblPr><w:tblGrid>"
        ));
        for _ in 0..columns {
            self.body.push_str(&format!("<w:gridCol w:w=\"{width}\"/>"));
        }
        self.body.push_str("</w:tblGrid>");
        let parts = parts(&table.grid());
        let rows = table.rows.iter().zip(&parts);
        for (at, (row, parts)) in rows.filter(|(row, _)| !row.is_empty()).enumerate() {
            self.body.push_str("<w:tr>");
            if table.header && at == 0 {
                self.body.push_str("<w:trPr><w:tblHeader/></w:trPr>");
            }
            for part in parts {
                self.body.push_str(&format!(
                    "<w:tc><w:tcPr><w:tcW w:type=\"dxa\" w:w=\"{}\"/>",
                    width * part.columns
                ));
                if part.columns > 1 {
                    self.body
                        .push_str(&format!("<w:gridSpan w:val=\"{}\"/>", part.columns));
                }
                self.body.push_str(match (part.first, part.last) {
                    (true, true) => "",
                    (true, false) => "<w:vMerge w:val=\"restart\"/>",
                    (false, _) => "<w:vMerge/>",
                });
                self.body.push_str("</w:tcPr>");
                self.columns = columns.div_ceil(part.columns);
                self.open_paragraph(None, &Context::default(), None);
                self.body
                    .push_str(match table.align.get(part.column).copied().flatten() {
                        None => "",
                        Some(Align::Center) => "<w:jc w:val=\"center\"/>",
                        Some(Align::Right) => "<w:jc w:val=\"right\"/>",
                        Some(_) => "<w:jc w:val=\"left\"/>",
                    });
                self.body.push_str("</w:pPr>");
                self.inlines(&row[part.column], Format::default())?;
                self.body.push_str("</w:p></w:tc>");
            }
            self.body.push_str("</w:tr>");
        }
        self.body.push_str("</w:tbl>");
        self.columns = 1;
        self.last_was_table = true;
        Ok(())
    }

    /// `<w:p><w:pPr>` with the style, numbering or list indent; the caller
    /// closes `</w:pPr>`.
    fn open_paragraph(
        &mut self,
        style: Option<&str>,
        context: &Context,
        number: Option<(usize, u32)>,
    ) {
        self.last_was_table = false;
        self.room = context.room(self.columns);
        self.body.push_str("<w:p><w:pPr>");
        if let Some(style) = style {
            self.body
                .push_str(&format!("<w:pStyle w:val=\"{style}\"/>"));
        }
        match (number, context.depth) {
            (Some((id, level)), _) => self.body.push_str(&format!(
                "<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{id}\"/></w:numPr>"
            )),
            // A list item's later blocks line up with its text.
            (None, Some(depth)) => self
                .body
                .push_str(&format!("<w:ind w:left=\"{}\"/>", 720 * (depth + 1))),
            (None, None) => {}
        }
    }

    fn paragraph(
        &mut self,
        style: Option<&str>,
        context: &Context,
        number: Option<(usize, u32)>,
        content: &[Inline],
    ) -> Result<()> {
        self.open_paragraph(style, context, number);
        self.body.push_str("</w:pPr>");
        self.inlines(content, Format::default())?;
        self.body.push_str("</w:p>");
        Ok(())
    }

    fn inlines(&mut self, content: &[Inline], format: Format) -> Result<()> {
        for inline in content {
            match inline {
                Inline::Text(text) => self.text_runs(text, format)?,
                Inline::Code(text) => self.text_runs(
                    text,
                    Format {
                        code: true,
                        ..format
                    },
                )?,
                Inline::Emphasis(inner) => self.inlines(
                    inner,
                    Format {
                        italic: true,
                        ..format
                    },
                )?,
                Inline::Strong(inner) => self.inlines(
                    inner,
                    Format {
                        bold: true,
                        ..format
                    },
                )?,
                Inline::SoftBreak => self.text_runs(" ", format)?,
                Inline::HardBreak => self.body.push_str("<w:r><w:br/></w:r>"),
                Inline::Link {
                    url,
                    title,
                    content,
                } => self.link(url, title, content, format)?,
                Inline::Image {
                    url,
                    title,
                    alt,
                    width,
                    height,
                } if is_data(url) => self.picture(url, title, alt, (*width, *height), format)?,
                Inline::Image {
                    url, title, alt, ..
                } if alt.is_empty() => {
                    self.link(url, title, &[Inline::Text(url.clone())], format)?
                }
                Inline::Image {
                    url, title, alt, ..
                } => self.link(url, title, alt, format)?,
                _ => return Err(Error::UnsupportedFeature("docx: unknown inline")),
            }
        }
        Ok(())
    }

    fn picture(
        &mut self,
        url: &str,
        title: &str,
        alt: &[Inline],
        size: Size,
        format: Format,
    ) -> Result<()> {
        let Some(file) = self.media.add(url, &KINDS) else {
            return self.inlines(alt, format);
        };
        let (width, height) = inches(file.size, size, self.room);
        // English metric units, 914400 an inch.
        let emu = |inches: f64| ((inches * 914_400.0) as u64).max(1);
        let (cx, cy) = (emu(width), emu(height));
        self.pictures += 1;
        let n = self.pictures;
        self.body.push_str(&format!(
            "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">\
             <wp:extent cx=\"{cx}\" cy=\"{cy}\"/><wp:docPr id=\"{n}\" name=\"Picture {n}\""
        ));
        for (name, text) in [("descr", plain_text(alt)), ("title", title.to_owned())] {
            if !text.is_empty() {
                self.body.push_str(&format!(" {name}=\""));
                escape(&mut self.body, &text).then_some(()).ok_or(CONTROL)?;
                self.body.push('"');
            }
        }
        let name = &file.name;
        self.body.push_str(&format!(
            "/><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\
             <pic:pic><pic:nvPicPr><pic:cNvPr id=\"{n}\" name=\"image{name}\"/><pic:cNvPicPr/></pic:nvPicPr>\
             <pic:blipFill><a:blip r:embed=\"image{name}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>\
             <pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>\
             <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic>\
             </a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"
        ));
        Ok(())
    }

    fn link(&mut self, url: &str, title: &str, content: &[Inline], format: Format) -> Result<()> {
        // A link inside a link (HTML allows none) stays text.
        if format.link {
            return self.inlines(content, format);
        }
        self.links.push(url.to_owned());
        self.body.push_str(&format!(
            "<w:hyperlink r:id=\"rId{}\"",
            self.links.len() + 2
        ));
        if !title.is_empty() {
            self.body.push_str(" w:tooltip=\"");
            escape(&mut self.body, title).then_some(()).ok_or(CONTROL)?;
            self.body.push('"');
        }
        self.body.push('>');
        self.inlines(
            content,
            Format {
                link: true,
                ..format
            },
        )?;
        self.body.push_str("</w:hyperlink>");
        Ok(())
    }

    /// Runs for `text`: a tab or a line break each a run element of its own.
    fn text_runs(&mut self, text: &str, format: Format) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        self.body.push_str("<w:r>");
        let style = match (format.code, format.link) {
            (true, _) => Some("VerbatimChar"),
            (false, true) => Some("Hyperlink"),
            (false, false) => None,
        };
        if style.is_some() || format.bold || format.italic {
            self.body.push_str("<w:rPr>");
            if let Some(style) = style {
                self.body
                    .push_str(&format!("<w:rStyle w:val=\"{style}\"/>"));
            }
            if format.bold {
                self.body.push_str("<w:b/>");
            }
            if format.italic {
                self.body.push_str("<w:i/>");
            }
            self.body.push_str("</w:rPr>");
        }
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                self.body.push_str("<w:br/>");
            }
            for (j, piece) in line.split('\t').enumerate() {
                if j > 0 {
                    self.body.push_str("<w:tab/>");
                }
                if !piece.is_empty() {
                    self.body.push_str("<w:t xml:space=\"preserve\">");
                    escape(&mut self.body, piece).then_some(()).ok_or(CONTROL)?;
                    self.body.push_str("</w:t>");
                }
            }
        }
        self.body.push_str("</w:r>");
        Ok(())
    }
}

fn paragraph_style(context: &Context) -> Option<&'static str> {
    context.quote.then_some("Quote")
}
