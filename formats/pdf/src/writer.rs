//! Rows to pages, and pages to a file.

use std::collections::BTreeSet;

use primateria_core::{picture, Block, EncodeOptions, Encoder, Inline, Object, Result};

use crate::glyphs::{self, GLYPHS};
use crate::image::Picture;
use crate::typeset::{Fill, Row, Run, Style, Typesetter, OWN, PIXEL};

/// A4 in points, and its margins.
const PAGE: (f64, f64) = (595.28, 841.89);
const MARGIN: f64 = 72.0;

/// The fonts every reader has. The first is `F0`; see `font`.
const FONTS: [&str; 8] = [
    "Helvetica",
    "Helvetica-Bold",
    "Helvetica-Oblique",
    "Helvetica-BoldOblique",
    "Courier",
    "Courier-Bold",
    "Courier-Oblique",
    "Courier-BoldOblique",
];

fn font(style: Style) -> usize {
    usize::from(style.bold) + 2 * usize::from(style.italic) + 4 * usize::from(style.mono)
}

/// Lays a document out on A4 pages, in Helvetica at 11 points and Courier for
/// code, the fonts that every PDF reader brings itself. The same document gives
/// the same bytes.
///
/// Those fonts end at Windows-1252. The file holds a font of the other characters it
/// shows, whose glyphs this crate has: the Latin letters of other languages, Greek,
/// Cyrillic, arrows, mathematics, symbols, and emoji in black and white. An emoji made of
/// several shows each of them, and a flag its two letters. Bold and italic are drawn from
/// the same glyphs.
///
/// Headings are larger and bold, quotes have a bar beside them, code is on gray,
/// tables have a grid with their merged cells and the alignment of their columns. A
/// heading, and a table's header row, stay on the page of what follows. A table too
/// wide for the page gets smaller text, down to 4 points; after that, as in lines
/// of code, words are split. Links can be clicked.
///
/// A PNG or JPEG picture in a `data:` URL stands in its line of text, at the size
/// the document says, or else 96 pixels an inch, or smaller to fit; a JPEG file is
/// not compressed again. Pictures of other kinds are only their alternative text.
/// An image elsewhere becomes a link to its address showing its alternative text,
/// as images are not fetched. A document that is only pictures, each a paragraph, has
/// a page without margins for each, on its side if the picture is wide, with the
/// picture in the middle.
///
/// Left out are the titles of links and images, the alternative text of the
/// pictures shown, and the language of code.
///
/// Errors: `WouldLoseData("pdf: character without a glyph")` for the other scripts, such
/// as Chinese, Japanese, Arabic, Hebrew and Hindi.
#[derive(Debug, Default, Clone, Copy)]
pub struct PdfEncoder;

impl Encoder for PdfEncoder {
    /// `ClassMismatch` unless a document. Options are ignored.
    fn encode(&self, obj: &Object<'_>, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let blocks = &obj.document()?.blocks;
        if let Some(pictures) = only_pictures(blocks) {
            return Ok(picture_pages(&pictures));
        }
        let mut set = Typesetter::default();
        set.document(blocks)?;

        let mut file = File::new();
        let first_link = 3 + FONTS.len();
        let mut next = first_link + set.links.len();
        let mut pictures = String::new();
        for (i, picture) in set.pictures.iter().enumerate() {
            next += picture.objects();
            pictures += &format!("/I{i} {} 0 R ", next - 1);
        }
        let own = Own::of(&set.rows);
        let own_fonts = own.fonts(next);
        next += own.objects();
        let first_page = next;
        let pages = paginate(&set.rows);
        let kids: String = (0..pages.len())
            .map(|i| format!("{} 0 R ", first_page + 2 * i))
            .collect();
        let fonts: String = (0..FONTS.len())
            .map(|i| format!("/F{i} {} 0 R ", 3 + i))
            .collect();
        file.object(b"<< /Type /Catalog /Pages 2 0 R >>");
        file.object(
            format!(
                "<< /Type /Pages /Count {} /Kids [{kids}] /MediaBox [0 0 {} {}] \
                 /Resources << /Font << {fonts}{own_fonts}>> /XObject << {pictures}>> >> >>",
                pages.len(),
                PAGE.0,
                PAGE.1
            )
            .as_bytes(),
        );
        for name in FONTS {
            let font = format!(
                "<< /Type /Font /Subtype /Type1 /BaseFont /{name} /Encoding /WinAnsiEncoding >>"
            );
            file.object(font.as_bytes());
        }
        for url in &set.links {
            let mut action = b"<< /S /URI /URI ".to_vec();
            string(&mut action, &address(url));
            action.extend(b" >>");
            file.object(&action);
        }
        for picture in &set.pictures {
            picture.write(&mut file);
        }
        own.write(&mut file);
        for (i, page) in pages.iter().enumerate() {
            let links = annotations(page, first_link);
            file.object(
                format!(
                    "<< /Type /Page /Parent 2 0 R /Contents {} 0 R{links} >>",
                    first_page + 2 * i + 1
                )
                .as_bytes(),
            );
            let content = content(page, &set.pictures, &own);
            let content = miniz_oxide::deflate::compress_to_vec_zlib(&content, 6);
            file.stream("/Filter /FlateDecode", &content);
        }
        Ok(file.finish())
    }
}

/// The glyphs a document shows that are not in `FONTS`, and the fonts made of them: for
/// each style the same glyphs, under a name that tells the style.
struct Own {
    /// Places in `GLYPHS`. The first is glyph 1.
    places: Vec<u16>,
    /// As `font` numbers them.
    styles: BTreeSet<usize>,
}

impl Own {
    fn of(rows: &[Row]) -> Own {
        let runs = rows.iter().flat_map(|row| &row.runs);
        let runs = runs.filter(|run| run.text.first() >= Some(&OWN));
        let (mut places, mut styles) = (BTreeSet::new(), BTreeSet::new());
        for run in runs {
            places.extend(run.text.iter().map(|code| code - OWN));
            styles.insert(font(run.style));
        }
        Own {
            places: places.into_iter().collect(),
            styles,
        }
    }

    /// Those in the file: three for all styles, and three for each.
    fn objects(&self) -> usize {
        match self.styles.len() {
            0 => 0,
            styles => 3 + 3 * styles,
        }
    }

    /// The names of the fonts for a page, when the first object here is `first`.
    fn fonts(&self, first: usize) -> String {
        let names = self.styles.iter().zip(1..);
        names
            .map(|(style, i)| format!("/F{} {} 0 R ", FONTS.len() + style, first + 2 + 3 * i))
            .collect()
    }

    fn write(&self, file: &mut File) {
        if self.places.is_empty() {
            return;
        }
        let font = glyphs::font_file(&self.places);
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(&font, 6);
        let length = format!("/Filter /FlateDecode /Length1 {}", font.len());
        let font = file.stream(&length, &packed);

        let shown = || self.places.iter().map(|&place| &GLYPHS[usize::from(place)]);
        let mut map = "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
             /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
             /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
             1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n"
            .to_owned();
        let numbered: Vec<_> = shown().zip(1..).collect();
        // The format has at most 100 in a list.
        for part in numbered.chunks(100) {
            map += &format!("{} beginbfchar\n", part.len());
            for (glyph, i) in part {
                map += &format!("<{i:04X}> <");
                for unit in glyph.char.encode_utf16(&mut [0; 2]) {
                    map += &format!("{unit:04X}");
                }
                map += ">\n";
            }
            map += "endbfchar\n";
        }
        map += "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n";
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(map.as_bytes(), 6);
        let map = file.stream("/Filter /FlateDecode", &packed);
        let widths: String = shown().map(|glyph| format!("{} ", glyph.width)).collect();
        file.object(format!("[1 [{widths}]]").as_bytes());
        let widths = file.last();

        let [left, foot, right, top] = glyphs::BOX;
        for &style in &self.styles {
            let slant = style & 2 != 0;
            // Any six letters, which say that the font is not whole, and the style.
            let name = FONTS[style]
                .split_once('-')
                .map_or("Regular", |(_, name)| name);
            let name = match style & 4 != 0 {
                true => format!("PRIMAT+PrimateriaMono-{name}"),
                false => format!("PRIMAT+Primateria-{name}"),
            };
            // What the characters are is in the font; fixed width; slanted.
            let flags = 4 | (style >> 2 & 1) | usize::from(slant) << 6;
            file.object(
                format!(
                    "<< /Type /FontDescriptor /FontName /{name} /Flags {flags} \
                     /FontBBox [{left} {foot} {right} {top}] /ItalicAngle {} /Ascent 905 \
                     /Descent -212 /CapHeight 729 /StemV {} /FontFile2 {font} 0 R >>",
                    if slant { -12 } else { 0 },
                    if style & 1 != 0 { 120 } else { 80 },
                )
                .as_bytes(),
            );
            file.object(
                format!(
                    "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{name} \
                     /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
                     /FontDescriptor {} 0 R /W {widths} 0 R /CIDToGIDMap /Identity >>",
                    file.last()
                )
                .as_bytes(),
            );
            file.object(
                format!(
                    "<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H \
                     /DescendantFonts [{} 0 R] /ToUnicode {map} 0 R >>",
                    file.last()
                )
                .as_bytes(),
            );
        }
    }

    /// Shows a run of these glyphs with its foot at `x` and `y`. Bold letters have a line
    /// around them, which would blot out emoji; italic ones lean.
    fn show(&self, out: &mut Vec<u8>, run: &Run, x: f64, y: f64) {
        let glyph = |code: &u16| &GLYPHS[usize::from(code - OWN)];
        let letters = run.text.iter().any(|code| glyph(code).char.is_alphabetic());
        let bold = run.style.bold && letters;
        if bold {
            let color = if run.style.link.is_some() {
                "0 0.2 0.7"
            } else {
                "0 0 0"
            };
            out.extend(format!("q 2 Tr 1 j {} w {color} RG ", number(run.size * 0.04)).bytes());
        }
        let lean = if run.style.italic { "0.21" } else { "0" };
        out.extend(
            format!(
                "BT /F{} {} Tf 1 0 {lean} 1 {} {} Tm <",
                FONTS.len() + font(run.style),
                number(run.size),
                number(x),
                number(y)
            )
            .bytes(),
        );
        for code in &run.text {
            let glyph = self.places.partition_point(|place| place + OWN < *code) + 1;
            out.extend(format!("{glyph:04X}").bytes());
        }
        out.extend(if bold { "> Tj ET Q" } else { "> Tj ET" }.bytes());
    }
}

/// The pictures that are all there is in a document, each with its size in pixels.
fn only_pictures(blocks: &[Block]) -> Option<Vec<(Picture, (u32, u32))>> {
    let images = blocks.iter().map(|block| match block {
        Block::Paragraph(content) => match content.as_slice() {
            [Inline::Image {
                url, width, height, ..
            }] => Some((url, *width, *height)),
            _ => None,
        },
        _ => None,
    });
    // Before any is read, which takes longer.
    let images: Vec<_> = images.collect::<Option<_>>()?;
    let pictures = images.into_iter().map(|(url, width, height)| {
        let picture = Picture::read(&picture::from_url(url)?)?;
        let size = picture::shown(picture.size(), width, height);
        Some((picture, size))
    });
    let pictures: Vec<_> = pictures.collect::<Option<_>>()?;
    (!pictures.is_empty()).then_some(pictures)
}

/// A file with a page for each of `pictures`.
fn picture_pages(pictures: &[(Picture, (u32, u32))]) -> Vec<u8> {
    let mut file = File::new();
    file.object(b"<< /Type /Catalog /Pages 2 0 R >>");
    let mut last = 2;
    let kids = pictures.iter().map(|(picture, _)| {
        // The picture's objects, the page and its content.
        last += picture.objects() + 2;
        format!("{} 0 R", last - 1)
    });
    let kids = kids.collect::<Vec<_>>().join(" ");
    let count = pictures.len();
    file.object(format!("<< /Type /Pages /Count {count} /Kids [{kids}] >>").as_bytes());
    for (picture, size) in pictures {
        picture_page(&mut file, picture, *size);
    }
    file.finish()
}

/// Writes `picture` and a page with it in the middle, shown at a size in pixels. The page
/// lies on its side for a wide one.
fn picture_page(file: &mut File, picture: &Picture, (across, down): (u32, u32)) {
    let (wide, high) = match across > down {
        true => (PAGE.1, PAGE.0),
        false => PAGE,
    };
    let (width, height) = picture::fit((across, down), PIXEL, (wide, high));
    // No side is nothing, which has no matrix.
    let (width, height) = (width.max(0.1), height.max(0.1));
    let (x, y) = ((wide - width) / 2.0, (high - height) / 2.0);
    let matrix = picture.matrix(x, y, width, height).map(number).join(" ");

    let (wide, high) = (number(wide), number(high));
    picture.write(file);
    let image = file.last();
    file.object(
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {wide} {high}] \
             /Resources << /XObject << /I0 {image} 0 R >> >> /Contents {} 0 R >>",
            image + 2
        )
        .as_bytes(),
    );
    file.stream("", format!("q {matrix} cm /I0 Do Q").as_bytes());
}

/// A row and how far its top is from the page's.
type Placed<'a> = (f64, &'a Row);

/// Pages of rows, at least one. Rows that stay together move to the next page
/// together, unless they are too many for one.
fn paginate(rows: &[Row]) -> Vec<Vec<Placed<'_>>> {
    let bottom = PAGE.1 - MARGIN;
    let mut pages: Vec<Vec<Placed>> = vec![Vec::new()];
    let mut top = MARGIN;
    for group in rows.chunk_by(|before, _| before.keep) {
        let height: f64 = group.iter().map(|row| row.height).sum();
        let mut fresh = top + height > bottom && height <= bottom - MARGIN;
        for row in group {
            let page = pages.len() - 1;
            let empty = pages[page].is_empty();
            if !empty && (fresh || top + row.height > bottom) {
                pages.push(Vec::new());
                top = MARGIN;
            }
            fresh = false;
            let page = pages.len() - 1;
            if !(row.gap && pages[page].is_empty()) {
                pages[page].push((top, row));
                top += row.height;
            }
        }
    }
    pages
}

/// A number with at most two decimals.
fn number(value: f64) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn string(out: &mut Vec<u8>, text: &[u8]) {
    out.push(b'(');
    for &byte in text {
        if matches!(byte, b'(' | b')' | b'\\') {
            out.push(b'\\');
        }
        out.push(byte);
    }
    out.push(b')');
}

/// An address in ASCII, as the format has them.
fn address(url: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(url.len());
    for byte in url.bytes() {
        match byte {
            0x21..=0x7E => out.push(byte),
            _ => out.extend(format!("%{byte:02X}").bytes()),
        }
    }
    out
}

fn annotations(page: &[Placed], first_link: usize) -> String {
    let mut out = String::new();
    for (top, row) in page {
        for run in &row.runs {
            let Some(link) = run.style.link else { continue };
            let foot = PAGE.1 - top - run.foot;
            let left = MARGIN + run.x;
            let (below, above) = match run.style.picture {
                Some((.., height)) => (0.0, f64::from(height) * run.size),
                None => (0.25 * run.size, 0.8 * run.size),
            };
            out += &format!(
                "<< /Type /Annot /Subtype /Link /Border [0 0 0] /Rect [{} {} {} {}] /A {} 0 R >> ",
                number(left),
                number(foot - below),
                number(left + run.width),
                number(foot + above),
                first_link + link as usize
            );
        }
    }
    match out.is_empty() {
        true => out,
        false => format!(" /Annots [{out}]"),
    }
}

/// What a page draws: first the rectangles, then text and pictures in reading order.
fn content(page: &[Placed], pictures: &[Picture], own: &Own) -> Vec<u8> {
    let mut fills: Vec<Fill> = Vec::new();
    // Those of the row before.
    let mut before = 0..0;
    for (top, row) in page {
        let first = fills.len();
        for (i, fill) in row.fills.iter().enumerate() {
            let fill = Fill {
                top: top + fill.top,
                ..*fill
            };
            // One rectangle down a paragraph shows no seams.
            let above = before.clone().nth(i).map(|above| &mut fills[above]);
            match above {
                Some(above)
                    if (above.x, above.width, above.gray) == (fill.x, fill.width, fill.gray)
                        && (above.top + above.height - fill.top).abs() < 0.01 =>
                {
                    above.height += fill.height;
                    let longer = *above;
                    above.height = 0.0;
                    fills.push(longer);
                }
                _ => fills.push(fill),
            }
        }
        before = first..fills.len();
    }

    let mut out = Vec::new();
    for fill in fills.iter().filter(|fill| fill.height > 0.0) {
        out.extend(
            format!(
                "{} g {} {} {} {} re f\n",
                number(fill.gray),
                number(MARGIN + fill.x),
                number(PAGE.1 - fill.top - fill.height),
                number(fill.width),
                number(fill.height)
            )
            .bytes(),
        );
    }
    let runs = page
        .iter()
        .flat_map(|(top, row)| row.runs.iter().map(move |run| (top, run)));
    let mut runs: Vec<_> = runs.collect();
    runs.sort_by_key(|(_, run)| run.order);
    out.extend(b"0 g\n");
    for (top, run) in runs {
        let (x, y) = (MARGIN + run.x, PAGE.1 - top - run.foot);
        if let Some((i, _, height)) = run.style.picture {
            // No side is nothing, which has no matrix.
            let height = (f64::from(height) * run.size).max(0.1);
            let width = run.width.max(0.1);
            let matrix = pictures[i as usize].matrix(x, y, width, height);
            let matrix = matrix.map(number).join(" ");
            out.extend(format!("q {matrix} cm /I{i} Do Q\n").bytes());
            continue;
        }
        let link = run.style.link.is_some();
        out.extend(if link { "0 0.2 0.7 rg " } else { "" }.bytes());
        let bytes = run.text.iter().map(|&code| u8::try_from(code).ok());
        match bytes.collect::<Option<Vec<u8>>>() {
            Some(text) => {
                out.extend(
                    format!(
                        "BT /F{} {} Tf {} {} Td ",
                        font(run.style),
                        number(run.size),
                        number(x),
                        number(y)
                    )
                    .bytes(),
                );
                string(&mut out, &text);
                out.extend(b" Tj ET");
            }
            None => own.show(&mut out, run, x, y),
        }
        out.extend(if link { " 0 g\n" } else { "\n" }.bytes());
    }
    out
}

/// The objects, numbered from 1 as they come, and where each starts.
pub(crate) struct File {
    bytes: Vec<u8>,
    starts: Vec<usize>,
}

impl File {
    pub(crate) fn new() -> File {
        File {
            // Bytes past ASCII tell programs that the file is not text.
            bytes: b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec(),
            starts: Vec::new(),
        }
    }

    fn object(&mut self, body: &[u8]) {
        self.starts.push(self.bytes.len());
        let number = self.starts.len();
        self.bytes.extend(format!("{number} 0 obj\n").bytes());
        self.bytes.extend(body);
        self.bytes.extend(b"\nendobj\n");
    }

    /// A stream with `dictionary` and its length; its number.
    pub(crate) fn stream(&mut self, dictionary: &str, data: &[u8]) -> usize {
        self.starts.push(self.bytes.len());
        let (number, length) = (self.starts.len(), data.len());
        let head = format!("{number} 0 obj\n<< {dictionary} /Length {length} >>\nstream\n");
        self.bytes.extend(head.bytes());
        self.bytes.extend(data);
        self.bytes.extend(b"\nendstream\nendobj\n");
        number
    }

    /// The number of the object added last.
    pub(crate) fn last(&self) -> usize {
        self.starts.len()
    }

    pub(crate) fn finish(mut self) -> Vec<u8> {
        let (table, count) = (self.bytes.len(), self.starts.len() + 1);
        let mut end = format!("xref\n0 {count}\n0000000000 65535 f \n");
        for start in &self.starts {
            end += &format!("{start:010} 00000 n \n");
        }
        end += &format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n");
        self.bytes.extend(end.bytes());
        self.bytes
    }
}
