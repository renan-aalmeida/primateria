//! The document IR to RTF that Word, WordPad, LibreOffice and pandoc open.

use primateria_core::table::parts;
use primateria_core::{
    picture, Align, Block, EncodeOptions, Encoder, Error, Inline, Object, Result, Table,
};

use crate::docx_write::{Context, LEVELS};
use crate::media::{inches, is_data, plain_text, Size};

/// Writes an RTF document with the styles `DocxEncoder` uses, which `RtfDecoder`
/// reads back: headings, quotes, code, lists that each count from their own start,
/// links with their titles as tooltips, a paragraph with a line below as a thematic
/// break, and tables with a grid, full width with equal columns, the header row in
/// bold and repeated on each page, with their merged cells and the alignment of
/// their columns. A picture in a `data:` URL is kept as it is if it is PNG or JPEG,
/// at the size the document says, or else 96 pixels an inch, or smaller to fit the
/// page, and is only its alt text otherwise. An image elsewhere becomes a link to
/// its URL showing its alt text. All characters beyond ASCII are Unicode escapes,
/// so the text is the same in any reader's code page.
///
/// Errors: `WouldLoseData` for a control character, or lists nested deeper than
/// Word's nine levels.
#[derive(Debug, Default, Clone, Copy)]
pub struct RtfEncoder;

const HEADER: &str = r"{\rtf1\ansi\ansicpg1252\uc1\deff0{\fonttbl{\f0\fswiss\fcharset0 Calibri;}{\f1\fmodern\fprq1\fcharset0 Consolas;}{\f2\fnil\fcharset2 Symbol;}}
{\colortbl;\red5\green99\blue193;}
{\stylesheet{\sa160\sl259\slmult1\f0\fs22 Normal;}
";

/// The number, look and name of each paragraph style after the headings.
const QUOTE: (u8, &str, &str) = (7, r"\ri720\sa160\sl259\slmult1\f0\i\fs22", "Quote");
const CODE: (u8, &str, &str) = (8, r"\f1\fs20", "Source Code");
const PLAIN: (u8, &str, &str) = (0, r"\sa160\sl259\slmult1\f0\fs22", "Normal");
const HEADINGS: [(u8, &str, &str); 6] = [
    (1, r"\sb240\sa80\keepn\outlinelevel0\f0\b\fs32", "heading 1"),
    (2, r"\sb240\sa80\keepn\outlinelevel1\f0\b\fs26", "heading 2"),
    (3, r"\sb240\sa80\keepn\outlinelevel2\f0\b\fs24", "heading 3"),
    (4, r"\sb240\sa80\keepn\outlinelevel3\f0\b\fs22", "heading 4"),
    (5, r"\sb240\sa80\keepn\outlinelevel4\f0\b\fs22", "heading 5"),
    (6, r"\sb240\sa80\keepn\outlinelevel5\f0\b\fs22", "heading 6"),
];

type Style = &'static (u8, &'static str, &'static str);

impl Encoder for RtfEncoder {
    fn encode(&self, obj: &Object<'_>, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let mut writer = Writer::default();
        writer.blocks(&obj.document()?.blocks, &Context::default())?;
        // Word wants a paragraph after a table that ends the file.
        if writer.after_table || writer.body.is_empty() {
            writer.body.push_str("\\pard\\plain\\par\n");
        }
        let mut out = HEADER.to_owned();
        for (number, look, name) in HEADINGS.iter().chain([&QUOTE, &CODE]) {
            out.push_str(&format!("{{\\s{number}{look} {name};}}\n"));
        }
        out.push_str("{\\*\\cs9\\f1\\fs20 Verbatim Char;}\n{\\*\\cs10\\ul\\cf1 Hyperlink;}}\n");
        if !writer.lists.is_empty() {
            lists(&writer.lists, &mut out);
        }
        // As Word does unless told not to: no first line of a paragraph alone on a page.
        // LibreOffice does not draw a picture that starts a page in such a list item.
        out.push_str("\\widowctrl\n");
        out.push_str(&writer.body);
        out.push_str("}\n");
        Ok(out.into_bytes())
    }
}

/// Word's tables of lists: one that all lists with bullets use, and one for each
/// other list. LibreOffice and pandoc miss a first number that is not in the
/// list's own definition.
fn lists(lists: &[(Option<u64>, u32)], out: &mut String) {
    let numbered = |(_, (start, _)): &(usize, &(Option<u64>, u32))| start.is_some();
    let numbered = lists.iter().enumerate().filter(numbered);
    let defined = numbered.map(|(i, &(start, level))| (i + 1, start.unwrap_or(1), level));
    out.push_str("{\\*\\listtable");
    for (id, start, used) in [(0, 0, 0)].into_iter().chain(defined) {
        out.push_str(&format!("{{\\list\\listtemplateid{}", id + 1));
        for level in 0..LEVELS {
            let (kind, text) = match id {
                // A bullet of the Symbol font.
                0 => (
                    23,
                    "{\\leveltext\\'01\\u-3913 ?;}{\\levelnumbers;}\\f2".to_owned(),
                ),
                _ => (
                    0,
                    format!("{{\\leveltext\\'02\\'{level:02x}.;}}{{\\levelnumbers\\'01;}}"),
                ),
            };
            let start = if level == used { start } else { 1 };
            out.push_str(&format!(
                "{{\\listlevel\\levelnfc{kind}\\levelnfcn{kind}\\leveljc0\\leveljcn0\\levelfollow0\
                 \\levelstartat{start}{text}\\fi-360\\li{}}}\n",
                720 * (level + 1)
            ));
        }
        out.push_str(&format!("\\listid{}}}\n", id + 1));
    }
    out.push_str("}\n{\\*\\listoverridetable");
    for (i, (start, _)) in lists.iter().enumerate() {
        let number = i + 1;
        let id = if start.is_some() { number + 1 } else { 1 };
        out.push_str(&format!(
            "{{\\listoverride\\listid{id}\\listoverridecount0\\ls{number}}}\n"
        ));
    }
    out.push_str("}\n");
}

/// The place of a paragraph that starts an item of a list: the list's number,
/// its level, and the item's own number.
type Marker = (usize, u32, Option<u64>);

#[derive(Default)]
struct Writer {
    body: String,
    /// The first number and level of each list.
    lists: Vec<(Option<u64>, u32)>,
    after_table: bool,
    /// Inches a line has in the paragraph being written.
    room: f64,
}

impl Writer {
    fn blocks(&mut self, blocks: &[Block], context: &Context) -> Result<()> {
        for block in blocks {
            self.block(block, context, None)?;
        }
        Ok(())
    }

    fn block(&mut self, block: &Block, context: &Context, marker: Option<Marker>) -> Result<()> {
        let plain = if context.quote { &QUOTE } else { &PLAIN };
        match block {
            Block::Paragraph(content) => self.paragraph(plain, context, marker, content),
            Block::Heading { level, content } => {
                let style = &HEADINGS[usize::from(level.clamp(&1, &6) - 1)];
                self.paragraph(style, context, marker, content)
            }
            Block::ThematicBreak => {
                self.open_paragraph(&PLAIN, context, marker);
                self.body.push_str("\\brdrb\\brdrs\\brdrw15\\brsp20\\par\n");
                Ok(())
            }
            Block::Code { text, .. } => {
                self.open_paragraph(&CODE, context, marker);
                self.text(text)?;
                self.body.push_str("\\par\n");
                Ok(())
            }
            Block::Quote(blocks) => {
                let inner = Context {
                    quote: true,
                    ..*context
                };
                if blocks.is_empty() && marker.is_some() {
                    return self.paragraph(&QUOTE, &inner, marker, &[]);
                }
                for (i, block) in blocks.iter().enumerate() {
                    self.block(block, &inner, marker.filter(|_| i == 0))?;
                }
                Ok(())
            }
            Block::List { start, items, .. } => {
                let level = context.depth.map_or(0, |depth| depth + 1);
                if level >= LEVELS {
                    return Err(Error::WouldLoseData(
                        "rtf: lists nest deeper than nine levels",
                    ));
                }
                if start.is_some_and(|start| start > i32::MAX as u64) {
                    return Err(Error::WouldLoseData("rtf: list number too large"));
                }
                self.lists.push((*start, level));
                let list = self.lists.len();
                let inner = Context {
                    depth: Some(level),
                    ..*context
                };
                for (at, item) in items.iter().enumerate() {
                    let marker = Some((list, level, start.map(|start| start + at as u64)));
                    if item.is_empty() {
                        self.paragraph(plain, &inner, marker, &[])?;
                    }
                    for (i, block) in item.iter().enumerate() {
                        self.block(block, &inner, marker.filter(|_| i == 0))?;
                    }
                }
                Ok(())
            }
            Block::Table(table) => self.table(table),
            _ => Err(Error::UnsupportedFeature("rtf: unknown block")),
        }
    }

    fn table(&mut self, table: &Table) -> Result<()> {
        let columns = table.columns();
        if columns == 0 {
            return Ok(());
        }
        // Two tables in a row would be one.
        if self.after_table {
            self.body.push_str("\\pard\\plain\\par\n");
        }
        let parts = parts(&table.grid());
        let rows = table.rows.iter().zip(&parts);
        for (at, (row, parts)) in rows.filter(|(row, _)| !row.is_empty()).enumerate() {
            let header = table.header && at == 0;
            self.body.push_str("\\trowd\\trgaph108\\trleft0");
            if header {
                self.body.push_str("\\trhdr");
            }
            for part in parts {
                self.body.push_str(match (part.first, part.last) {
                    (true, true) => "",
                    (true, false) => "\\clvmgf",
                    (false, _) => "\\clvmrg",
                });
                for side in ["t", "l", "b", "r"] {
                    self.body
                        .push_str(&format!("\\clbrdr{side}\\brdrs\\brdrw10"));
                }
                // Twips: a letter page's 6.5 inch text width, shared out.
                let end = part.column + part.columns;
                self.body
                    .push_str(&format!("\\cellx{}", 9360 * end / columns));
            }
            self.body.push('\n');
            for part in parts {
                self.body.push_str("\\pard\\plain\\intbl");
                self.body
                    .push_str(match table.align.get(part.column).copied().flatten() {
                        None => "",
                        Some(Align::Center) => "\\qc",
                        Some(Align::Right) => "\\qr",
                        Some(_) => "\\ql",
                    });
                self.body.push_str("\\f0\\fs22");
                if header {
                    self.body.push_str("\\b");
                }
                self.body.push(' ');
                self.room = Context::default().room(columns.div_ceil(part.columns));
                self.inlines(&row[part.column], false)?;
                self.body.push_str("\\cell\n");
            }
            self.body.push_str("\\row\n");
        }
        self.after_table = true;
        Ok(())
    }

    /// The start of a paragraph, ready for its text.
    fn open_paragraph(&mut self, style: Style, context: &Context, marker: Option<Marker>) {
        self.after_table = false;
        self.room = context.room(1);
        let (number, look, _) = style;
        self.body.push_str("\\pard\\plain");
        if *number > 0 {
            self.body.push_str(&format!("\\s{number}"));
        }
        let depth = context.depth.map_or(0, |depth| depth + 1);
        let indent = 720 * (depth + u32::from(context.quote));
        if let Some((list, level, _)) = marker {
            self.body
                .push_str(&format!("\\ls{list}\\ilvl{level}\\fi-360"));
        }
        if indent > 0 {
            self.body.push_str(&format!("\\li{indent}"));
        }
        self.body.push_str(look);
        self.body.push(' ');
        // What readers that know no lists show.
        match marker {
            Some((.., Some(number))) => self
                .body
                .push_str(&format!("{{\\listtext {number}.\\tab}}")),
            Some(_) => self.body.push_str("{\\listtext\\f2\\'b7\\tab}"),
            None => {}
        }
    }

    fn paragraph(
        &mut self,
        style: Style,
        context: &Context,
        marker: Option<Marker>,
        content: &[Inline],
    ) -> Result<()> {
        self.open_paragraph(style, context, marker);
        self.inlines(content, false)?;
        self.body.push_str("\\par\n");
        Ok(())
    }

    fn inlines(&mut self, content: &[Inline], in_link: bool) -> Result<()> {
        for inline in content {
            match inline {
                Inline::Text(text) => self.text(text)?,
                Inline::Code(text) => {
                    self.body.push_str("{\\cs9\\f1\\fs20 ");
                    self.text(text)?;
                    self.body.push('}');
                }
                Inline::Emphasis(inner) => {
                    self.body.push_str("{\\i ");
                    self.inlines(inner, in_link)?;
                    self.body.push('}');
                }
                Inline::Strong(inner) => {
                    self.body.push_str("{\\b ");
                    self.inlines(inner, in_link)?;
                    self.body.push('}');
                }
                Inline::SoftBreak => self.body.push(' '),
                Inline::HardBreak => self.body.push_str("\\line "),
                Inline::Link {
                    url,
                    title,
                    content,
                } => self.link(url, title, content, in_link)?,
                Inline::Image {
                    url,
                    alt,
                    width,
                    height,
                    ..
                } if is_data(url) => self.picture(url, alt, (*width, *height), in_link)?,
                Inline::Image {
                    url, title, alt, ..
                } if alt.is_empty() => {
                    self.link(url, title, &[Inline::Text(url.clone())], in_link)?;
                }
                Inline::Image {
                    url, title, alt, ..
                } => self.link(url, title, alt, in_link)?,
                _ => return Err(Error::UnsupportedFeature("rtf: unknown inline")),
            }
        }
        Ok(())
    }

    fn picture(&mut self, url: &str, alt: &[Inline], said: Size, in_link: bool) -> Result<()> {
        let bytes = picture::from_url(url).unwrap_or_default();
        let (kind, size) = (picture::kind(&bytes), picture::size(&bytes));
        let (Some(kind @ ("png" | "jpeg")), Some((width, height))) = (kind, size) else {
            return self.inlines(alt, in_link);
        };
        self.body.push_str("{\\pict");
        let description = plain_text(alt);
        if !description.is_empty() {
            self.body
                .push_str("{\\*\\picprop{\\sp{\\sn wzDescription}{\\sv ");
            self.text(&description)?;
            self.body.push_str("}}}");
        }
        let (across, down) = inches(size, said, self.room);
        self.body.push_str(&format!(
            "\\{kind}blip\\picw{width}\\pich{height}\\picwgoal{:.0}\\pichgoal{:.0}",
            across * 1440.0,
            down * 1440.0
        ));
        for line in bytes.chunks(64) {
            self.body.push('\n');
            for byte in line {
                let digits =
                    [byte >> 4, byte & 15].map(|digit| b"0123456789abcdef"[digit as usize]);
                self.body.extend(digits.map(char::from));
            }
        }
        self.body.push_str("}\n");
        Ok(())
    }

    fn link(&mut self, url: &str, title: &str, content: &[Inline], in_link: bool) -> Result<()> {
        // A link inside a link (HTML allows none) stays text.
        if in_link {
            return self.inlines(content, in_link);
        }
        let quoted = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
        let mut code = match url.strip_prefix('#') {
            Some(place) => format!("HYPERLINK \\l \"{}\"", quoted(place)),
            None => format!("HYPERLINK \"{}\"", quoted(url)),
        };
        if !title.is_empty() {
            code.push_str(&format!(" \\o \"{}\"", quoted(title)));
        }
        // The code in a group of its own: pandoc drops the link otherwise.
        self.body.push_str("{\\field{\\*\\fldinst{");
        self.text(&code)?;
        self.body.push_str("}}{\\fldrslt{\\cs10\\ul\\cf1 ");
        self.inlines(content, true)?;
        self.body.push_str("}}}");
        Ok(())
    }

    fn text(&mut self, text: &str) -> Result<()> {
        for c in text.chars() {
            match c {
                '\\' | '{' | '}' => self.body.extend(['\\', c]),
                '\n' => self.body.push_str("\\line "),
                '\t' => self.body.push_str("\\tab "),
                c if c < ' ' => {
                    return Err(Error::WouldLoseData("rtf: control character in text"));
                }
                ' '..='~' => self.body.push(c),
                // UTF-16, each unit as a signed number (pandoc takes the space for
                // granted), and what a reader
                // that knows no Unicode shows.
                _ => {
                    for unit in c.encode_utf16(&mut [0; 2]) {
                        self.body.push_str(&format!("\\u{} ?", *unit as i16));
                    }
                }
            }
        }
        Ok(())
    }
}
