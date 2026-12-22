//! Rows to pages, and pages to a file.

use primateria_core::{EncodeOptions, Encoder, Object, Result};

use crate::typeset::{Fill, Row, Style, Typesetter};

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
/// Headings are larger and bold, quotes have a bar beside them, code is on
/// gray, tables have a grid. A heading, and a table's header row, stay on the
/// page of what follows. A table too wide for the page gets smaller text, down to
/// 4 points; after that, as in lines of code, words are split. Links can be
/// clicked; an image becomes a link to its address showing its alternative
/// text, as images are not fetched. The titles of links and images and the
/// language of code are left out.
///
/// Errors: `WouldLoseData("pdf: character outside Windows-1252")`, which has the
/// letters of Western European languages.
#[derive(Debug, Default, Clone, Copy)]
pub struct PdfEncoder;

impl Encoder for PdfEncoder {
    /// `ClassMismatch` unless a document. Options are ignored.
    fn encode(&self, obj: &Object<'_>, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let mut set = Typesetter::default();
        set.document(&obj.document()?.blocks)?;

        let mut file = File::new();
        let first_link = 3 + FONTS.len();
        let first_page = first_link + set.links.len();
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
                 /Resources << /Font << {fonts}>> >> >>",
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
        for (i, page) in pages.iter().enumerate() {
            let links = annotations(page, first_link);
            file.object(
                format!(
                    "<< /Type /Page /Parent 2 0 R /Contents {} 0 R{links} >>",
                    first_page + 2 * i + 1
                )
                .as_bytes(),
            );
            let content = miniz_oxide::deflate::compress_to_vec_zlib(&content(page), 6);
            let mut stream = format!(
                "<< /Length {} /Filter /FlateDecode >>\nstream\n",
                content.len()
            )
            .into_bytes();
            stream.extend(content);
            stream.extend(b"\nendstream");
            file.object(&stream);
        }
        Ok(file.finish())
    }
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
            out += &format!(
                "<< /Type /Annot /Subtype /Link /Border [0 0 0] /Rect [{} {} {} {}] /A {} 0 R >> ",
                number(left),
                number(foot - 0.25 * run.size),
                number(left + run.width),
                number(foot + 0.8 * run.size),
                first_link + link as usize
            );
        }
    }
    match out.is_empty() {
        true => out,
        false => format!(" /Annots [{out}]"),
    }
}

/// What a page draws: first the rectangles, then the text in reading order.
fn content(page: &[Placed]) -> Vec<u8> {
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
        let link = run.style.link.is_some();
        out.extend(if link { "0 0.2 0.7 rg " } else { "" }.bytes());
        out.extend(
            format!(
                "BT /F{} {} Tf {} {} Td ",
                font(run.style),
                number(run.size),
                number(MARGIN + run.x),
                number(PAGE.1 - top - run.foot)
            )
            .bytes(),
        );
        string(&mut out, &run.text);
        out.extend(b" Tj ET");
        out.extend(if link { " 0 g\n" } else { "\n" }.bytes());
    }
    out
}

/// The objects, numbered from 1 as they come, and where each starts.
struct File {
    bytes: Vec<u8>,
    starts: Vec<usize>,
}

impl File {
    fn new() -> File {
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

    fn finish(mut self) -> Vec<u8> {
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
