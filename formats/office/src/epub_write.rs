//! EPUB 3 books from the document IR.

use primateria_core::{Block, EncodeOptions, Encoder, Error, Inline, Object, Result, Table};
use primateria_format_html::{body, plain_text};

use crate::media::{is_data, Media};
use crate::zip;

const CONTAINER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n\
<rootfiles>\n\
<rootfile full-path=\"EPUB/content.opf\" media-type=\"application/oebps-package+xml\" />\n\
</rootfiles>\n\
</container>\n";

/// Encodes a document as an EPUB 3 book: a chapter page for each level-1
/// heading (and one for what comes before the first), pages written as the
/// HTML encoder writes a body, and a table of contents listing the
/// chapters. The book's title is its first heading's text ("Untitled"
/// without one), its language `und` (undetermined: the IR has none). The
/// identifier is derived from the content and every date is fixed, so the
/// same document always gives the same bytes. A picture in a `data:` URL is
/// a file of the book if it is PNG, JPEG, GIF, WebP or SVG, and is only its
/// alt text otherwise. An image elsewhere becomes a link to its URL showing
/// its alt text, as in DOCX: images are not fetched, and an EPUB may not point
/// at images outside the book.
///
/// Errors: `WouldLoseData` for text with characters XML cannot hold
/// (control characters other than tab and line breaks).
#[derive(Debug, Default, Clone, Copy)]
pub struct EpubEncoder;

impl Encoder for EpubEncoder {
    fn encode(&self, object: &Object<'_>, _options: &EncodeOptions) -> Result<Vec<u8>> {
        let mut media = Media::default();
        let blocks = blocks(&object.document()?.blocks, &mut media);
        let book_title = first_heading(&blocks).unwrap_or_else(|| "Untitled".to_owned());
        let mut parts: Vec<(String, Vec<u8>)> = vec![
            ("mimetype".into(), b"application/epub+zip".to_vec()),
            (
                "META-INF/container.xml".into(),
                CONTAINER.as_bytes().to_vec(),
            ),
        ];
        let (mut manifest, mut spine, mut toc) = (String::new(), String::new(), String::new());
        let mut hash = Fnv::default();
        for (n, chapter) in chapters(&blocks).into_iter().enumerate() {
            let html = body(chapter);
            if html.chars().any(|c| matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')) {
                return Err(Error::WouldLoseData("epub: a control character XML cannot hold"));
            }
            hash.write(html.as_bytes());
            let title = first_heading(chapter).unwrap_or_else(|| (n + 1).to_string());
            let id = format!("ch{:03}", n + 1);
            manifest.push_str(&format!(
                "<item id=\"{id}\" href=\"text/{id}.xhtml\" media-type=\"application/xhtml+xml\" />\n"
            ));
            spine.push_str(&format!("<itemref idref=\"{id}\" />\n"));
            toc.push_str(&format!(
                "<li><a href=\"text/{id}.xhtml\">{title}</a></li>\n"
            ));
            parts.push((
                format!("EPUB/text/{id}.xhtml"),
                page(&title, &html).into_bytes(),
            ));
        }
        for file in media.files {
            let name = &file.name;
            hash.write(&file.bytes);
            manifest.push_str(&format!(
                "<item id=\"image{name}\" href=\"images/{name}\" media-type=\"image/{}\" />\n",
                file.kind
            ));
            parts.push((format!("EPUB/images/{name}"), file.bytes));
        }
        let nav = page(
            &book_title,
            &format!("<nav epub:type=\"toc\" id=\"toc\">\n<ol>\n{toc}</ol>\n</nav>\n"),
        );
        let package = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"book-id\">\n\
<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n\
<dc:identifier id=\"book-id\">urn:uuid:{}</dc:identifier>\n\
<dc:title>{book_title}</dc:title>\n\
<dc:language>und</dc:language>\n\
<meta property=\"dcterms:modified\">1980-01-01T00:00:00Z</meta>\n\
</metadata>\n\
<manifest>\n\
<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\" />\n\
{manifest}</manifest>\n\
<spine>\n{spine}</spine>\n\
</package>\n",
            hash.uuid()
        );
        // The package and table of contents come before the pages they list.
        parts.insert(2, ("EPUB/content.opf".into(), package.into_bytes()));
        parts.insert(3, ("EPUB/nav.xhtml".into(), nav.into_bytes()));
        zip::write(&parts)
    }
}

/// An XHTML page around a body.
fn page(title: &str, body: &str) -> String {
    // Not every reader makes a large picture fit, and a side of a smaller one would stay.
    let style = match body.contains("<img ") {
        true => "<style>img { max-width: 100%; } img[width] { height: auto; }</style>\n",
        false => "",
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n\
<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\">\n\
<head>\n<meta charset=\"utf-8\" />\n<title>{title}</title>\n{style}</head>\n<body>\n{body}</body>\n</html>\n"
    )
}

/// The blocks from each level-1 heading to the next; what comes before the
/// first is a chapter of its own. Always at least one.
fn chapters(blocks: &[Block]) -> Vec<&[Block]> {
    let mut chapters = Vec::new();
    let mut start = 0;
    for (at, block) in blocks.iter().enumerate() {
        if at > start && matches!(block, Block::Heading { level: 1, .. }) {
            chapters.push(&blocks[start..at]);
            start = at;
        }
    }
    chapters.push(&blocks[start..]);
    chapters
}

/// The first heading's text, escaped, on one line.
fn first_heading(blocks: &[Block]) -> Option<String> {
    blocks.iter().find_map(|block| match block {
        Block::Heading { content, .. } => {
            let text = plain_text(content).replace('\n', " ");
            (!text.trim().is_empty()).then_some(text)
        }
        _ => None,
    })
}

/// Blocks with their pictures in `media`, and links to the images elsewhere.
fn blocks(content: &[Block], media: &mut Media) -> Vec<Block> {
    content.iter().map(|inner| block(inner, media)).collect()
}

fn block(block: &Block, media: &mut Media) -> Block {
    match block {
        Block::Paragraph(content) => Block::Paragraph(inlines(content, false, media)),
        Block::Heading { level, content } => Block::Heading {
            level: *level,
            content: inlines(content, false, media),
        },
        Block::Quote(content) => Block::Quote(blocks(content, media)),
        Block::List {
            start,
            tight,
            items,
        } => Block::List {
            start: *start,
            tight: *tight,
            items: items.iter().map(|item| blocks(item, media)).collect(),
        },
        Block::Table(table) => {
            let mut cells = |row: &Vec<Vec<Inline>>| {
                row.iter().map(|cell| inlines(cell, false, media)).collect()
            };
            let mut out = Table::new(table.header, table.rows.iter().map(&mut cells).collect());
            out.align.clone_from(&table.align);
            out.spans.clone_from(&table.spans);
            Block::Table(out)
        }
        other => other.clone(),
    }
}

/// Inlines with each image a file of the book, or a link to it showing its alt
/// text; inside a link, as just the alt text (links do not nest).
fn inlines(content: &[Inline], in_link: bool, media: &mut Media) -> Vec<Inline> {
    const KINDS: [&str; 5] = ["png", "jpeg", "gif", "webp", "svg+xml"];
    let mut out = Vec::with_capacity(content.len());
    for inline in content {
        match inline {
            Inline::Image {
                url,
                title,
                alt,
                width,
                height,
            } if is_data(url) => match media.add(url, &KINDS) {
                Some(file) => out.push(Inline::Image {
                    url: format!("../images/{}", file.name),
                    title: title.clone(),
                    alt: alt.clone(),
                    width: *width,
                    height: *height,
                }),
                None => out.extend(inlines(alt, in_link, media)),
            },
            Inline::Image { alt, .. } if in_link => out.extend(inlines(alt, true, media)),
            Inline::Image {
                url, title, alt, ..
            } => out.push(Inline::Link {
                url: url.clone(),
                title: title.clone(),
                content: inlines(alt, true, media),
            }),
            Inline::Link {
                url,
                title,
                content,
            } => out.push(Inline::Link {
                url: url.clone(),
                title: title.clone(),
                content: inlines(content, true, media),
            }),
            Inline::Emphasis(inner) => out.push(Inline::Emphasis(inlines(inner, in_link, media))),
            Inline::Strong(inner) => out.push(Inline::Strong(inlines(inner, in_link, media))),
            other => out.push(other.clone()),
        }
    }
    out
}

/// FNV-1a, run twice with different offsets for 128 bits.
struct Fnv([u64; 2]);

impl Default for Fnv {
    fn default() -> Self {
        Self([0xcbf2_9ce4_8422_2325, 0x6c62_272e_07bb_0142])
    }
}

impl Fnv {
    fn write(&mut self, bytes: &[u8]) {
        for hash in &mut self.0 {
            for &b in bytes {
                *hash = (*hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }

    /// A version 8 (custom) UUID from the hash.
    fn uuid(&self) -> String {
        let [hi, lo] = self.0;
        let hi = (hi & !0xF000) | 0x8000;
        let lo = (lo & !(0b11 << 62)) | (0b10 << 62);
        format!(
            "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
            hi >> 32,
            (hi >> 16) & 0xFFFF,
            hi & 0xFFFF,
            lo >> 48,
            lo & 0xFFFF_FFFF_FFFF
        )
    }
}
