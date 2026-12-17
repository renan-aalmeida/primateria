#![deny(unsafe_code)]
//! Primateria office crate. Office Open XML (ECMA-376): Excel workbooks
//! (`.xlsx`) as data and Word documents (`.docx`) as documents; and
//! OpenDocument (ODF 1.3), LibreOffice's own: spreadsheets (`.ods`) as data
//! and text documents (`.odt`) as documents. Both are ZIP
//! packages of XML parts; this crate reads stored and deflated members and
//! the parts it needs, and writes deflated packages.
//!
//! `XlsxDecoder` reads the values Excel saved (formula results, not formulas)
//! into the shape CSV decodes to, so a sheet converts straight to CSV, JSON
//! or YAML; `XlsxEncoder` writes that shape back as typed cells.
//! `DocxDecoder` reads the text structure: headings, paragraphs, lists,
//! quotes, code, bold, italic, links; `DocxEncoder` writes it with the same
//! style names. See each for what is left out.

mod docx;
mod docx_write;
mod ods;
mod odt;
mod xlsx;
mod xlsx_write;
mod xml;
mod zip;

use primateria_core::{Confidence, Limits, Probe};

pub use docx::DocxDecoder;
pub use docx_write::DocxEncoder;
pub use ods::OdsDecoder;
pub use odt::OdtDecoder;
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
    if !input.starts_with(b"PK\x03\x04") {
        return Confidence::No;
    }
    let mimetype = zip::Archive::open(input)
        .ok()
        .and_then(|archive| archive.read("mimetype", &Limits::default()).ok().flatten());
    let Some(mimetype) = mimetype else {
        return Confidence::No;
    };
    let mimetype = String::from_utf8_lossy(&mimetype);
    let mimetype = mimetype.trim();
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
