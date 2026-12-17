#![deny(unsafe_code)]
//! Primateria office crate. Office Open XML (ECMA-376): Excel workbooks
//! (`.xlsx`) as data and Word documents (`.docx`) as documents; and
//! OpenDocument (ODF 1.3), LibreOffice's own: spreadsheets (`.ods`) as data
//! and text documents (`.odt`) as documents; and EPUB books (`.epub`) as
//! documents, their pages read by the HTML decoder. Both are ZIP
//! packages of XML parts; this crate reads stored and deflated members and
//! the parts it needs, and writes deflated packages.
//!
//! `XlsxDecoder` reads the values Excel saved (formula results, not formulas)
//! into the shape CSV decodes to, so a sheet converts straight to CSV, JSON
//! or YAML; `XlsxEncoder` writes that shape back as typed cells.
//! `DocxDecoder` reads the text structure: headings, paragraphs, lists,
//! quotes, code, bold, italic, links, tables; `DocxEncoder` writes it with
//! the same style names, and `OdtDecoder` and `OdtEncoder` do both for
//! OpenDocument text. See each for what is left out.

mod docx;
mod docx_write;
mod epub;
mod epub_write;
mod ods;
mod ods_write;
mod odt;
mod odt_write;
mod xlsx;
mod xlsx_write;
mod xml;
mod zip;

use primateria_core::{Confidence, Limits, Probe};

pub use docx::DocxDecoder;
pub use docx_write::DocxEncoder;
pub use epub::EpubDecoder;
pub use epub_write::EpubEncoder;
pub use ods::OdsDecoder;
pub use ods_write::OdsEncoder;
pub use odt::OdtDecoder;
pub use odt_write::OdtEncoder;
pub use xlsx::XlsxDecoder;
pub use xlsx_write::XlsxEncoder;

/// `Certain` for a ZIP package holding `main`; `No` otherwise.
fn package_holds(input: &[u8], main: &str) -> Confidence {
    if !input.starts_with(b"PK\x03\x04") {
        return Confidence::No;
    }
    match zip::Archive::open(input) {
        Ok(archive) if archive.contains(main) => Confidence::Certain,
        _ => Confidence::No,
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct XlsxProbe;

impl Probe for XlsxProbe {
    /// `Certain` for a ZIP package with `xl/workbook.xml`.
    fn probe(&self, input: &[u8]) -> Confidence {
        package_holds(input, "xl/workbook.xml")
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DocxProbe;

impl Probe for DocxProbe {
    /// `Certain` for a ZIP package with `word/document.xml`.
    fn probe(&self, input: &[u8]) -> Confidence {
        package_holds(input, "word/document.xml")
    }
}

/// `Certain` for an OpenDocument package whose `mimetype` member is `kind`
/// or its template; `No` otherwise.
fn odf_is(input: &[u8], kind: &str) -> Confidence {
    let Some(mimetype) = mimetype(input) else {
        return Confidence::No;
    };
    if mimetype == kind || mimetype.strip_prefix(kind) == Some("-template") {
        Confidence::Certain
    } else {
        Confidence::No
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct OdsProbe;

impl Probe for OdsProbe {
    /// `Certain` for an OpenDocument spreadsheet (or template) package.
    fn probe(&self, input: &[u8]) -> Confidence {
        odf_is(input, "application/vnd.oasis.opendocument.spreadsheet")
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct OdtProbe;

impl Probe for OdtProbe {
    /// `Certain` for an OpenDocument text (or template) package.
    fn probe(&self, input: &[u8]) -> Confidence {
        odf_is(input, "application/vnd.oasis.opendocument.text")
    }
}

/// The `mimetype` member OpenDocument and EPUB packages start with.
fn mimetype(input: &[u8]) -> Option<String> {
    if !input.starts_with(b"PK\x03\x04") {
        return None;
    }
    let archive = zip::Archive::open(input).ok()?;
    let mimetype = archive.read("mimetype", &Limits::default()).ok()??;
    Some(String::from_utf8_lossy(&mimetype).trim().to_owned())
}

#[derive(Debug, Default, Clone, Copy)]
pub struct EpubProbe;

impl Probe for EpubProbe {
    /// `Certain` for an EPUB package (`mimetype` is `application/epub+zip`).
    fn probe(&self, input: &[u8]) -> Confidence {
        match mimetype(input) {
            Some(kind) if kind == "application/epub+zip" => Confidence::Certain,
            _ => Confidence::No,
        }
    }
}
