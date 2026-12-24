#![deny(unsafe_code)]
//! Primateria office crate: the files of Microsoft Office and LibreOffice, and
//! EPUB and MOBI books. Spreadsheets (`.xlsx`, `.ods`, `.xls`) decode to data;
//! documents (`.docx`, `.odt`, `.rtf`, `.doc`, `.epub`, `.mobi`) and slides (`.pptx`,
//! `.odp`) to documents. Office Open XML (ECMA-376), OpenDocument (ODF 1.3) and
//! EPUB are ZIP packages of XML parts: this crate reads stored and deflated
//! members and the parts it needs, and writes deflated packages. XLS and DOC,
//! the binary formats of Office 97 to 2003, are streams in a compound file,
//! and are decode only, as slides are; so are MOBI books, HTML in the records
//! of a Palm database.
//!
//! `XlsxDecoder` reads the values Excel saved (formula results, not formulas)
//! into the shape CSV decodes to, so a sheet converts straight to CSV, JSON
//! or YAML; `XlsxEncoder` writes that shape back as typed cells.
//! `DocxDecoder` reads the text structure: headings, paragraphs, lists,
//! quotes, code, bold, italic, links, tables; `DocxEncoder` writes it with
//! the same style names, and `OdtDecoder` and `OdtEncoder` do both for
//! OpenDocument text, `RtfDecoder` and `RtfEncoder` for RTF. See each for what
//! is left out. A picture in a DOCX, ODT, EPUB, PPTX or ODP file is an image
//! with a `data:` address that holds the file, and is written back from one.

mod cfb;
mod codepage;
mod doc;
mod docx;
mod docx_write;
mod edges;
mod epub;
mod epub_write;
mod media;
mod mobi;
mod numbering;
mod ods;
mod ods_write;
mod odt;
mod odt_write;
mod pptx;
mod rtf;
mod rtf_write;
mod xls;
mod xlsx;
mod xlsx_write;
mod xml;
mod zip;

use primateria_core::{Confidence, Limits, Probe};

pub use doc::DocDecoder;
pub use docx::DocxDecoder;
pub use docx_write::DocxEncoder;
pub use epub::EpubDecoder;
pub use epub_write::EpubEncoder;
pub use mobi::{MobiDecoder, MobiProbe};
pub use ods::OdsDecoder;
pub use ods_write::OdsEncoder;
pub use odt::{OdpDecoder, OdtDecoder};
pub use odt_write::OdtEncoder;
pub use pptx::PptxDecoder;
pub use rtf::RtfDecoder;
pub use rtf_write::RtfEncoder;
pub use xls::XlsDecoder;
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

#[derive(Debug, Default, Clone, Copy)]
pub struct OdpProbe;

impl Probe for OdpProbe {
    /// `Certain` for an OpenDocument presentation (or template) package.
    fn probe(&self, input: &[u8]) -> Confidence {
        odf_is(input, "application/vnd.oasis.opendocument.presentation")
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct PptxProbe;

impl Probe for PptxProbe {
    /// `Certain` for a ZIP package with `ppt/presentation.xml`.
    fn probe(&self, input: &[u8]) -> Confidence {
        package_holds(input, "ppt/presentation.xml")
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RtfProbe;

impl Probe for RtfProbe {
    /// `Certain` for a file that starts with `{\rtf`.
    fn probe(&self, input: &[u8]) -> Confidence {
        if input.starts_with(b"{\\rtf") {
            Confidence::Certain
        } else {
            Confidence::No
        }
    }
}

/// `Certain` for a compound file holding a stream of `names`; `No` otherwise.
fn compound_holds(input: &[u8], names: &[&str]) -> Confidence {
    match cfb::Compound::open(input) {
        Ok(file) if names.iter().any(|name| file.contains(name)) => Confidence::Certain,
        _ => Confidence::No,
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DocProbe;

impl Probe for DocProbe {
    /// `Certain` for a compound file with a `WordDocument` stream.
    fn probe(&self, input: &[u8]) -> Confidence {
        compound_holds(input, &["WordDocument"])
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct XlsProbe;

impl Probe for XlsProbe {
    /// `Certain` for a compound file with a `Workbook` stream, or `Book`, the
    /// one of Excel 5 and 95.
    fn probe(&self, input: &[u8]) -> Confidence {
        compound_holds(input, &["Workbook", "Book"])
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
