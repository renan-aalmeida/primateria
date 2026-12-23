//! EPUB 2 and 3 books (OCF ZIP, OPF package) into the document IR.

use std::collections::HashMap;

use primateria_core::picture::{each_image, to_url};
use primateria_core::{DecodeContext, Decoder, Document, Error, Inline, Object, Result};
use primateria_format_html::decode_page;

use crate::xml::{attr, Token, Tokens};
use crate::zip::Archive;

/// Decodes the book's text in reading order: every spine item that is
/// XHTML or HTML, read as the HTML decoder reads a page, one after the
/// other. Items marked `linear="no"` (covers, pop-up notes) are left out,
/// as are the navigation document, styles and fonts. The images of the pages
/// are `data:` URLs.
///
/// Errors: `Corrupt("epub: ...")`/`Corrupt("zip: ...")` for a package
/// without a readable container, package document or spine item;
/// `UnsupportedFeature` for an encrypted book (`META-INF/encryption.xml`
/// naming a content document, as DRM does); the HTML decoder's errors and
/// core's limits for the text.
#[derive(Debug, Default, Clone, Copy)]
pub struct EpubDecoder;

impl Decoder for EpubDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let archive = Archive::open(input)?;
        let part = |name: &str| -> Result<Vec<u8>> {
            archive
                .read(name, limits)?
                .ok_or(Error::Corrupt("epub: missing package part"))
        };
        let package = rootfile(&part("META-INF/container.xml")?)?;
        let base = package.rsplit_once('/').map_or("", |(dir, _)| dir);
        let encrypted = match archive.read("META-INF/encryption.xml", limits)? {
            Some(bytes) => encrypted_parts(&bytes)?,
            None => Vec::new(),
        };
        let mut blocks = Vec::new();
        // A small book can show one large picture many times, or one large table.
        let (mut shown, mut covered) = (0, 0);
        for href in spine(&part(&package)?)? {
            let path = resolve(base, &href);
            if encrypted.contains(&path) {
                return Err(Error::UnsupportedFeature("epub: encrypted content (DRM)"));
            }
            let page = part(&path)?;
            let mut document = decode_page(&page, ctx, &mut covered)?;
            let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
            each_image(&mut document.blocks, &mut |image| {
                let Inline::Image { url, .. } = image else {
                    return Ok(());
                };
                // Another address names no part: `https:` is no folder.
                let part = resolve(folder, url);
                if encrypted.contains(&part) {
                    return Ok(());
                }
                let picture = archive.read(&part, limits)?;
                if let Some(data) = picture.and_then(|bytes| to_url(&bytes)) {
                    shown += data.len();
                    limits.check_input_len(shown)?;
                    *url = data;
                }
                Ok(())
            })?;
            blocks.extend(document.blocks);
        }
        Ok(Object::Document(Document { blocks }))
    }
}

/// The package document's path from `META-INF/container.xml`.
fn rootfile(bytes: &[u8]) -> Result<String> {
    let mut tokens = Tokens::new(bytes)?;
    while let Some(token) = tokens.next_token()? {
        if let Token::Start {
            name: "rootfile",
            attrs,
            ..
        } = token
        {
            if let Some(path) = attr(attrs, "full-path") {
                return Ok(path.into_owned());
            }
        }
    }
    Err(Error::Corrupt("epub: container names no package document"))
}

/// The hrefs of the spine's linear XHTML and HTML items, in order.
fn spine(bytes: &[u8]) -> Result<Vec<String>> {
    let mut tokens = Tokens::new(bytes)?;
    let mut manifest: HashMap<String, (String, String)> = HashMap::new();
    let mut order = Vec::new();
    while let Some(token) = tokens.next_token()? {
        let Token::Start { name, attrs, .. } = token else {
            continue;
        };
        // Package documents may prefix the OPF namespace (`opf:item`).
        match name.rsplit(':').next() {
            Some("item") => {
                if let (Some(id), Some(href)) = (attr(attrs, "id"), attr(attrs, "href")) {
                    let kind = attr(attrs, "media-type").unwrap_or_default().into_owned();
                    manifest.insert(id.into_owned(), (href.into_owned(), kind));
                }
            }
            Some("itemref") if attr(attrs, "linear").is_none_or(|l| l != "no") => {
                if let Some(id) = attr(attrs, "idref") {
                    order.push(id.into_owned());
                }
            }
            _ => {}
        }
    }
    let pages: Vec<String> = order
        .iter()
        .filter_map(|id| manifest.get(id))
        .filter(|(_, kind)| kind == "application/xhtml+xml" || kind == "text/html")
        .map(|(href, _)| href.clone())
        .collect();
    if pages.is_empty() {
        return Err(Error::Corrupt("epub: empty spine"));
    }
    Ok(pages)
}

/// Content documents `META-INF/encryption.xml` lists, by package path.
fn encrypted_parts(bytes: &[u8]) -> Result<Vec<String>> {
    let mut tokens = Tokens::new(bytes)?;
    let mut parts = Vec::new();
    while let Some(token) = tokens.next_token()? {
        if let Token::Start { name, attrs, .. } = token {
            if name.rsplit(':').next() == Some("CipherReference") {
                if let Some(uri) = attr(attrs, "URI") {
                    parts.push(resolve("", &uri));
                }
            }
        }
    }
    Ok(parts)
}

/// An href relative to the package document's folder as a path in the ZIP:
/// percent escapes decoded, any fragment dropped, `.` and `..` resolved.
fn resolve(base: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or_default();
    let mut bytes = Vec::with_capacity(href.len());
    let mut rest = href.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        let hex = |d: u8| char::from(d).to_digit(16);
        match (b, tail) {
            (b'%', [h, l, ..]) if hex(*h).is_some() && hex(*l).is_some() => {
                bytes.push((hex(*h).unwrap_or(0) * 16 + hex(*l).unwrap_or(0)) as u8);
                rest = &tail[2..];
            }
            _ => {
                bytes.push(b);
                rest = tail;
            }
        }
    }
    let href = String::from_utf8_lossy(&bytes);
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for part in href.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::resolve;

    #[test]
    fn hrefs_resolve_against_the_package_folder() {
        assert_eq!(resolve("EPUB", "text/ch001.xhtml"), "EPUB/text/ch001.xhtml");
        assert_eq!(
            resolve("OEBPS/x", "../Text/A%20b.xhtml#p1"),
            "OEBPS/Text/A b.xhtml"
        );
        assert_eq!(resolve("", "./c%C3%A9u.html"), "céu.html");
        assert_eq!(resolve("a", "%zz"), "a/%zz");
    }
}

#[cfg(test)]
mod package_tests {
    use primateria_core::{Block, DecodeContext, Decoder, Error, Inline, Limits, Object};

    use super::EpubDecoder;
    use crate::zip;

    const CONTAINER: &str = "<?xml version=\"1.0\"?><container version=\"1.0\" \
        xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles>\
        <rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/>\
        </rootfiles></container>";

    /// An EPUB 2 package (prefixed OPF elements) with a cover outside the
    /// reading order and a chapter whose name needs percent-decoding.
    fn book(extra: &[(&str, &str)]) -> Vec<u8> {
        let opf = "<?xml version=\"1.0\"?><opf:package xmlns:opf=\"http://www.idpf.org/2007/opf\" version=\"2.0\">\
            <opf:manifest>\
            <opf:item id=\"cover\" href=\"cover.xhtml\" media-type=\"application/xhtml+xml\"/>\
            <opf:item id=\"c1\" href=\"Text/Chapter%201.xhtml\" media-type=\"application/xhtml+xml\"/>\
            <opf:item id=\"c2\" href=\"../two.html\" media-type=\"text/html\"/>\
            <opf:item id=\"css\" href=\"s.css\" media-type=\"text/css\"/>\
            </opf:manifest><opf:spine>\
            <opf:itemref idref=\"cover\" linear=\"no\"/><opf:itemref idref=\"c1\"/>\
            <opf:itemref idref=\"css\"/><opf:itemref idref=\"c2\"/>\
            </opf:spine></opf:package>";
        let mut parts = vec![
            ("mimetype", "application/epub+zip"),
            ("META-INF/container.xml", CONTAINER),
            ("OEBPS/content.opf", opf),
            ("OEBPS/cover.xhtml", "<html><body><p>Cover</p></body></html>"),
            (
                "OEBPS/Text/Chapter 1.xhtml",
                "<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><body><h1>One</h1></body></html>",
            ),
            ("two.html", "<p>Two<br/>lines</p>"),
        ];
        parts.extend_from_slice(extra);
        let parts: Vec<(&str, Vec<u8>)> = parts
            .into_iter()
            .map(|(n, d)| (n, d.as_bytes().to_vec()))
            .collect();
        zip::write(&parts).unwrap()
    }

    fn decode(input: &[u8]) -> Result<Vec<Block>, Error> {
        match EpubDecoder.decode(input, &DecodeContext::new(&Limits::default()))? {
            Object::Document(document) => Ok(document.blocks),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn spine_order_without_non_linear_items() {
        let text = |t: &str| Inline::Text(t.into());
        assert_eq!(
            decode(&book(&[])).unwrap(),
            [
                Block::Heading {
                    level: 1,
                    content: vec![text("One")]
                },
                Block::Paragraph(vec![text("Two"), Inline::HardBreak, text("lines")]),
            ]
        );
    }

    #[test]
    fn covered_cells_count_over_all_the_pages() {
        // One chapter of 59 covered cells, read as often as the spine names it.
        let read = |times: usize| {
            let opf = format!(
                "<package><manifest><item id=\"c\" href=\"c.html\" media-type=\"text/html\"/></manifest>\
                 <spine>{}</spine></package>",
                "<itemref idref=\"c\"/>".repeat(times)
            );
            let parts = [
                ("META-INF/container.xml", CONTAINER),
                ("OEBPS/content.opf", &opf),
                ("OEBPS/c.html", "<table><tr><td colspan=60>a<td>b</table>"),
            ];
            let parts = parts.map(|(name, data)| (name, data.as_bytes().to_vec()));
            let limits = Limits {
                max_data_nodes: 100,
                ..Limits::default()
            };
            EpubDecoder
                .decode(&zip::write(&parts).unwrap(), &DecodeContext::new(&limits))
                .map(|_| ())
        };
        assert!(read(1).is_ok());
        assert!(matches!(read(2), Err(Error::LimitExceeded("data nodes"))));
    }

    #[test]
    fn refusals() {
        let drm = "<encryption xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\" \
            xmlns:enc=\"http://www.w3.org/2001/04/xmlenc#\"><enc:EncryptedData><enc:CipherData>\
            <enc:CipherReference URI=\"OEBPS/Text/Chapter%201.xhtml\"/></enc:CipherData>\
            </enc:EncryptedData></encryption>";
        assert!(matches!(
            decode(&book(&[("META-INF/encryption.xml", drm)])),
            Err(Error::UnsupportedFeature(_))
        ));
        let no_container = zip::write(&[("mimetype", b"application/epub+zip".to_vec())]).unwrap();
        assert!(matches!(decode(&no_container), Err(Error::Corrupt(_))));
    }
}
