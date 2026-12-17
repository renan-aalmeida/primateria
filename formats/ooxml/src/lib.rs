#![deny(unsafe_code)]
//! Primateria Office Open XML crate: Excel workbooks (`.xlsx`) as data and
//! Word documents (`.docx`) as documents, per ECMA-376. Both are ZIP
//! packages of XML parts; this crate reads stored and deflated members and
//! the parts it needs. Decoding only: there are no encoders yet.
//!
//! `XlsxDecoder` reads the values Excel saved (formula results, not formulas)
//! into the shape CSV decodes to, so a sheet converts straight to CSV, JSON
//! or YAML. `DocxDecoder` reads the text structure: headings, paragraphs,
//! lists, bold, italic, links; see each decoder for what is left out.

mod docx;
mod xlsx;
mod xml;
mod zip;

use primateria_core::{Confidence, Probe};

pub use docx::DocxDecoder;
pub use xlsx::XlsxDecoder;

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
