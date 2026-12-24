//! The document IR to an OpenDocument text package LibreOffice and pandoc
//! open.

use primateria_core::{
    Align, Block, EncodeOptions, Encoder, Error, Inline, Object, Result, Slot, Table,
};

use crate::media::{inches, is_data, plain_text, Media, Size, KINDS};
use crate::xml::escape;
use crate::zip;

/// Writes a LibreOffice text document with the style names the decoder, LibreOffice
/// and pandoc read: headings as `text:h` at their outline level (`Heading 1`–`6`),
/// quotes as `Quotations`, code blocks as `Preformatted Text` (a line break per
/// line), inline code as `Source Text`, a thematic break as an empty `Horizontal
/// Line` paragraph. Each list gets its own list style, numbered from its start or
/// bulleted, so each restarts; a link's title becomes its `office:title`. A table
/// has its header in `table:table-header-rows`, in the bold `Table Heading` style,
/// and keeps merged cells, the alignment of columns, and rows of different lengths
/// as they are. Spaces ODF would collapse (runs, a leading space) are written as
/// `text:s`. A picture in a `data:` URL is kept as it is if it is PNG, JPEG, GIF,
/// EMF or WMF, at the size the document says, or else 96 pixels an inch, or smaller
/// to fit the page, and is only its alt text otherwise. An image elsewhere becomes
/// a link to its URL showing its alt text, as images are not fetched.
///
/// Errors: `WouldLoseData` for a control character XML cannot hold, or
/// lists nested deeper than ODF's ten levels.
#[derive(Debug, Default, Clone, Copy)]
pub struct OdtEncoder;

const CONTROL: Error = Error::WouldLoseData("odt: control character in text");
const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
const NS: &str = "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" \
xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" \
xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" \
xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\" \
xmlns:xlink=\"http://www.w3.org/1999/xlink\" office:version=\"1.3\"";

/// ODF's limit on list levels.
const LEVELS: u32 = 10;

const MANIFEST: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.3\">\n\
<manifest:file-entry manifest:full-path=\"/\" manifest:version=\"1.3\" manifest:media-type=\"application/vnd.oasis.opendocument.text\"/>\n\
<manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/>\n\
<manifest:file-entry manifest:full-path=\"styles.xml\" manifest:media-type=\"text/xml\"/>\n";

/// Bold, italic and both, for spans (`T1`–`T3`).
const TEXT_STYLES: &str = "<style:style style:name=\"T1\" style:family=\"text\"><style:text-properties fo:font-weight=\"bold\"/></style:style>\
<style:style style:name=\"T2\" style:family=\"text\"><style:text-properties fo:font-style=\"italic\"/></style:style>\
<style:style style:name=\"T3\" style:family=\"text\"><style:text-properties fo:font-weight=\"bold\" fo:font-style=\"italic\"/></style:style>";

/// The styles of the cells in a column with an alignment, `Contents_left` say.
fn cell_styles(out: &mut String) {
    for name in ["Contents", "Heading"] {
        for side in ["left", "center", "right"] {
            out.push_str(&format!(
                "<style:style style:name=\"{name}_{side}\" style:family=\"paragraph\" \
style:parent-style-name=\"Table_20_{name}\"><style:paragraph-properties fo:text-align=\"{side}\"/></style:style>"
            ));
        }
    }
}

impl Encoder for OdtEncoder {
    fn encode(&self, obj: &Object<'_>, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let mut writer = Writer {
            columns: 1,
            ..Writer::default()
        };
        writer.blocks(&obj.document()?.blocks, false)?;
        if writer.body.is_empty() {
            writer.body.push_str("<text:p/>");
        }
        let mut content =
            format!("{DECL}<office:document-content {NS}><office:automatic-styles>{TEXT_STYLES}");
        cell_styles(&mut content);
        for (i, start) in writer.lists.iter().enumerate() {
            list_style(&mut content, i + 1, *start);
        }
        content.push_str("</office:automatic-styles><office:body><office:text>");
        content.push_str(&writer.body);
        content.push_str("</office:text></office:body></office:document-content>\n");
        let mut manifest = MANIFEST.to_owned();
        for file in &writer.media.files {
            manifest.push_str(&format!(
                "<manifest:file-entry manifest:full-path=\"Pictures/{}\" manifest:media-type=\"image/{}\"/>\n",
                file.name, file.kind
            ));
        }
        manifest.push_str("</manifest:manifest>\n");
        let mut parts = vec![
            (
                "mimetype".to_owned(),
                b"application/vnd.oasis.opendocument.text".to_vec(),
            ),
            ("META-INF/manifest.xml".to_owned(), manifest.into_bytes()),
            ("content.xml".to_owned(), content.into_bytes()),
            ("styles.xml".to_owned(), styles().into_bytes()),
        ];
        for file in writer.media.files {
            parts.push((format!("Pictures/{}", file.name), file.bytes));
        }
        zip::write(&parts)
    }
}

fn styles() -> String {
    let mut out = format!(
        "{DECL}<office:document-styles {NS}><office:font-face-decls>\
<style:font-face style:name=\"Liberation Mono\" svg:font-family=\"'Liberation Mono'\" style:font-family-generic=\"modern\" style:font-pitch=\"fixed\"/>\
</office:font-face-decls><office:styles>\
<style:style style:name=\"Standard\" style:family=\"paragraph\" style:class=\"text\">\
<style:paragraph-properties fo:margin-top=\"0in\" fo:margin-bottom=\"0.0835in\"/></style:style>\
<style:style style:name=\"Heading\" style:family=\"paragraph\" style:parent-style-name=\"Standard\" style:class=\"text\">\
<style:paragraph-properties fo:margin-top=\"0.1665in\" fo:margin-bottom=\"0.0835in\" fo:keep-with-next=\"always\"/>\
<style:text-properties fo:font-weight=\"bold\"/></style:style>"
    );
    for (level, size) in (1..=6).zip([130, 115, 101, 95, 85, 85]) {
        out.push_str(&format!(
            "<style:style style:name=\"Heading_20_{level}\" style:display-name=\"Heading {level}\" \
style:family=\"paragraph\" style:parent-style-name=\"Heading\" style:default-outline-level=\"{level}\" style:class=\"text\">\
<style:text-properties fo:font-size=\"{size}%\"/></style:style>"
        ));
    }
    out.push_str(
        "<style:style style:name=\"Quotations\" style:family=\"paragraph\" style:parent-style-name=\"Standard\" style:class=\"html\">\
<style:paragraph-properties fo:margin-left=\"0.3937in\" fo:margin-right=\"0.3937in\"/></style:style>\
<style:style style:name=\"Preformatted_20_Text\" style:display-name=\"Preformatted Text\" style:family=\"paragraph\" \
style:parent-style-name=\"Standard\" style:class=\"html\"><style:paragraph-properties fo:margin-top=\"0in\" fo:margin-bottom=\"0in\"/>\
<style:text-properties style:font-name=\"Liberation Mono\" fo:font-size=\"10pt\"/></style:style>\
<style:style style:name=\"Horizontal_20_Line\" style:display-name=\"Horizontal Line\" style:family=\"paragraph\" \
style:parent-style-name=\"Standard\" style:class=\"html\"><style:paragraph-properties fo:border-bottom=\"0.0138in double #808080\" \
fo:padding=\"0in\"/><style:text-properties fo:font-size=\"6pt\"/></style:style>\
<style:style style:name=\"Table_20_Contents\" style:display-name=\"Table Contents\" style:family=\"paragraph\" \
style:parent-style-name=\"Standard\" style:class=\"extra\"/>\
<style:style style:name=\"Table_20_Heading\" style:display-name=\"Table Heading\" style:family=\"paragraph\" \
style:parent-style-name=\"Table_20_Contents\" style:class=\"extra\"><style:paragraph-properties fo:text-align=\"center\"/>\
<style:text-properties fo:font-weight=\"bold\"/></style:style>\
<style:style style:name=\"Source_Text\" style:display-name=\"Source Text\" style:family=\"text\">\
<style:text-properties style:font-name=\"Liberation Mono\"/></style:style>\
<style:style style:name=\"Internet_20_link\" style:display-name=\"Internet link\" style:family=\"text\">\
<style:text-properties fo:color=\"#000080\" style:text-underline-style=\"solid\" style:text-underline-width=\"auto\" \
style:text-underline-color=\"font-color\"/></style:style></office:styles></office:document-styles>\n",
    );
    out
}

/// List style `L{n}`: every level numbered from `start`, or bulleted.
fn list_style(out: &mut String, n: usize, start: Option<u64>) {
    out.push_str(&format!("<text:list-style style:name=\"L{n}\">"));
    for level in 1..=LEVELS {
        let indent = format!(
            "<style:list-level-properties text:list-level-position-and-space-mode=\"label-alignment\">\
<style:list-level-label-alignment text:label-followed-by=\"listtab\" text:list-tab-stop-position=\"{0:.2}in\" \
fo:text-indent=\"-0.25in\" fo:margin-left=\"{0:.2}in\"/></style:list-level-properties>",
            0.25 * f64::from(level + 1)
        );
        match start {
            Some(start) => out.push_str(&format!(
                "<text:list-level-style-number text:level=\"{level}\" style:num-suffix=\".\" \
style:num-format=\"1\" text:start-value=\"{start}\">{indent}</text:list-level-style-number>"
            )),
            None => out.push_str(&format!(
                "<text:list-level-style-bullet text:level=\"{level}\" text:bullet-char=\"{}\">{indent}</text:list-level-style-bullet>",
                ['•', '◦', '▪'][(level as usize - 1) % 3]
            )),
        }
    }
    out.push_str("</text:list-style>");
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
    /// Each list's start (`None` for bullets), style `L{i + 1}`.
    lists: Vec<Option<u64>>,
    /// Open lists, outermost first: style number, and whether the open
    /// item is a `text:list-header` (an item carried on past a table).
    open: Vec<(usize, bool)>,
    tables: usize,
    /// The last character written in this paragraph is a space ODF would
    /// collapse another into, or there is none yet.
    space: bool,
    media: Media,
    /// How often a picture was shown.
    pictures: usize,
    /// The paragraph being written is in a quote.
    quote: bool,
    /// How many cells share a table's row.
    columns: usize,
}

impl Writer {
    fn blocks(&mut self, blocks: &[Block], quote: bool) -> Result<()> {
        for block in blocks {
            self.block(block, quote)?;
        }
        Ok(())
    }

    fn block(&mut self, block: &Block, quote: bool) -> Result<()> {
        self.quote = quote;
        match block {
            Block::Paragraph(content) => {
                let style = quote.then_some("Quotations");
                self.paragraph("p", style, content)
            }
            Block::Heading { level, content } => {
                let level = level.clamp(&1, &6);
                self.body
                    .push_str(&format!("<text:h text:style-name=\"Heading_20_{level}\" text:outline-level=\"{level}\">"));
                self.space = true;
                self.inlines(content, Format::default())?;
                self.body.push_str("</text:h>");
                Ok(())
            }
            Block::ThematicBreak => {
                self.body
                    .push_str("<text:p text:style-name=\"Horizontal_20_Line\"/>");
                Ok(())
            }
            Block::Code { text, .. } => {
                self.body
                    .push_str("<text:p text:style-name=\"Preformatted_20_Text\">");
                self.space = true;
                self.text(text, Format::default())?;
                self.body.push_str("</text:p>");
                Ok(())
            }
            Block::Quote(blocks) => self.blocks(blocks, true),
            Block::List { start, items, .. } => {
                if self.open.len() as u32 >= LEVELS {
                    return Err(Error::WouldLoseData(
                        "odt: lists nest deeper than ten levels",
                    ));
                }
                self.lists.push(*start);
                let style = self.lists.len();
                self.body
                    .push_str(&format!("<text:list text:style-name=\"L{style}\">"));
                self.open.push((style, false));
                for item in items {
                    self.body.push_str("<text:list-item>");
                    if item.is_empty() {
                        self.body.push_str("<text:p/>");
                    }
                    self.blocks(item, quote)?;
                    let Some((_, header)) = self.open.last_mut() else {
                        unreachable!("this list is open");
                    };
                    self.body.push_str(if *header {
                        "</text:list-header>"
                    } else {
                        "</text:list-item>"
                    });
                    *header = false;
                }
                self.open.pop();
                self.body.push_str("</text:list>");
                Ok(())
            }
            Block::Table(table) => {
                let columns = table.columns();
                if columns == 0 {
                    return Ok(());
                }
                // ODF has no table inside a list item, and LibreOffice drops
                // one: close the lists, and carry the item on past the table
                // in an unnumbered `text:list-header`, numbering continued.
                // shortcut: our decoder reads that header as a new item, so
                // blocks after a table in the same item come back as one.
                for (_, header) in self.open.iter().rev() {
                    self.body.push_str(if *header {
                        "</text:list-header></text:list>"
                    } else {
                        "</text:list-item></text:list>"
                    });
                }
                self.tables += 1;
                self.body.push_str(&format!(
                    "<table:table table:name=\"Table{}\"><table:table-column table:number-columns-repeated=\"{columns}\"/>",
                    self.tables
                ));
                self.rows(table, columns)?;
                self.body.push_str("</table:table>");
                self.columns = 1;
                for (style, header) in &mut self.open {
                    self.body.push_str(&format!(
                        "<text:list text:style-name=\"L{style}\" text:continue-numbering=\"true\"><text:list-header>"
                    ));
                    *header = true;
                }
                Ok(())
            }
            _ => Err(Error::UnsupportedFeature("odt: unknown block")),
        }
    }

    fn rows(&mut self, table: &Table, columns: usize) -> Result<()> {
        let grid = table.grid();
        let rows = table.rows.iter().zip(&grid);
        for (at, (row, slots)) in rows.filter(|(row, _)| !row.is_empty()).enumerate() {
            let head = table.header && at == 0;
            if head {
                self.body.push_str("<table:table-header-rows>");
            }
            self.body.push_str("<table:table-row>");
            let name = if head { "Heading" } else { "Contents" };
            for (column, (cell, slot)) in row.iter().zip(slots).enumerate() {
                let Slot::Cell {
                    rows,
                    columns: across,
                } = *slot
                else {
                    self.body.push_str("<table:covered-table-cell/>");
                    continue;
                };
                self.body
                    .push_str("<table:table-cell office:value-type=\"string\"");
                if rows > 1 || across > 1 {
                    self.body.push_str(&format!(
                        " table:number-columns-spanned=\"{across}\" table:number-rows-spanned=\"{rows}\""
                    ));
                }
                self.body.push('>');
                let style = match table.align.get(column).copied().flatten() {
                    Some(Align::Center) => format!("{name}_center"),
                    Some(Align::Right) => format!("{name}_right"),
                    Some(_) => format!("{name}_left"),
                    None => format!("Table_20_{name}"),
                };
                self.columns = columns.div_ceil(across);
                self.paragraph("p", Some(&style), cell)?;
                self.body.push_str("</table:table-cell>");
            }
            self.body.push_str("</table:table-row>");
            if head {
                self.body.push_str("</table:table-header-rows>");
            }
        }
        Ok(())
    }

    fn paragraph(&mut self, tag: &str, style: Option<&str>, content: &[Inline]) -> Result<()> {
        self.body.push_str(&format!("<text:{tag}"));
        if let Some(style) = style {
            self.body.push_str(&format!(" text:style-name=\"{style}\""));
        }
        self.body.push('>');
        self.space = true;
        self.inlines(content, Format::default())?;
        self.body.push_str(&format!("</text:{tag}>"));
        Ok(())
    }

    fn inlines(&mut self, content: &[Inline], format: Format) -> Result<()> {
        for inline in content {
            match inline {
                Inline::Text(text) => self.text(text, format)?,
                Inline::Code(text) => self.text(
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
                Inline::SoftBreak => self.text(" ", format)?,
                Inline::HardBreak => {
                    self.body.push_str("<text:line-break/>");
                    self.space = true;
                }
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
                _ => return Err(Error::UnsupportedFeature("odt: unknown inline")),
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
        let indent = 0.25 * (self.open.len() + 1) as f64;
        let quote = if self.quote { 0.8 } else { 0.0 };
        let room = match (self.columns, self.open.len()) {
            (1, 0) => 6.5 - quote,
            (1, _) => 6.5 - indent - quote,
            (columns, _) => 6.5 / columns as f64,
        };
        let (width, height) = inches(file.size, size, room.max(0.1));
        self.pictures += 1;
        self.body.push_str(&format!(
            "<draw:frame draw:name=\"Image{}\" text:anchor-type=\"as-char\" svg:width=\"{width:.4}in\" \
svg:height=\"{height:.4}in\"><draw:image xlink:href=\"Pictures/{}\" xlink:type=\"simple\" xlink:show=\"embed\" \
xlink:actuate=\"onLoad\"/>",
            self.pictures, file.name
        ));
        for (name, text) in [("title", title.to_owned()), ("desc", plain_text(alt))] {
            if !text.is_empty() {
                self.body.push_str(&format!("<svg:{name}>"));
                escape(&mut self.body, &text).then_some(()).ok_or(CONTROL)?;
                self.body.push_str(&format!("</svg:{name}>"));
            }
        }
        self.body.push_str("</draw:frame>");
        self.space = false;
        Ok(())
    }

    fn link(&mut self, url: &str, title: &str, content: &[Inline], format: Format) -> Result<()> {
        // A link inside a link (HTML allows none) stays text.
        if format.link {
            return self.inlines(content, format);
        }
        self.body.push_str(
            "<text:a xlink:type=\"simple\" text:style-name=\"Internet_20_link\" xlink:href=\"",
        );
        escape(&mut self.body, url).then_some(()).ok_or(CONTROL)?;
        self.body.push('"');
        if !title.is_empty() {
            self.body.push_str(" office:title=\"");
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
        self.body.push_str("</text:a>");
        Ok(())
    }

    /// `text` in spans for its formatting: tabs and line breaks as elements,
    /// and each space ODF would collapse as `text:s`.
    fn text(&mut self, text: &str, format: Format) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        let span = match (format.bold, format.italic) {
            (true, false) => Some("T1"),
            (false, true) => Some("T2"),
            (true, true) => Some("T3"),
            (false, false) => None,
        };
        if format.code {
            self.body
                .push_str("<text:span text:style-name=\"Source_Text\">");
        }
        if let Some(span) = span {
            self.body
                .push_str(&format!("<text:span text:style-name=\"{span}\">"));
        }
        let mut run = String::new();
        let mut spaces = 0usize;
        for c in text.chars() {
            if c == ' ' && self.space {
                spaces += 1;
                continue;
            }
            if spaces > 0 {
                self.flush(&mut run)?;
                self.body.push_str(&match spaces {
                    1 => "<text:s/>".to_owned(),
                    n => format!("<text:s text:c=\"{n}\"/>"),
                });
                spaces = 0;
            }
            match c {
                '\n' => {
                    self.flush(&mut run)?;
                    self.body.push_str("<text:line-break/>");
                    self.space = true;
                }
                '\t' => {
                    self.flush(&mut run)?;
                    self.body.push_str("<text:tab/>");
                    self.space = false;
                }
                c => {
                    run.push(c);
                    self.space = c == ' ';
                }
            }
        }
        self.flush(&mut run)?;
        if spaces > 0 {
            self.body.push_str(&match spaces {
                1 => "<text:s/>".to_owned(),
                n => format!("<text:s text:c=\"{n}\"/>"),
            });
        }
        if span.is_some() {
            self.body.push_str("</text:span>");
        }
        if format.code {
            self.body.push_str("</text:span>");
        }
        Ok(())
    }

    fn flush(&mut self, run: &mut String) -> Result<()> {
        escape(&mut self.body, run).then_some(()).ok_or(CONTROL)?;
        run.clear();
        Ok(())
    }
}
