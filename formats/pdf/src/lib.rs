#![deny(unsafe_code)]
//! Primateria PDF format crate: the text of a PDF as a `Document`, and documents
//! laid out on pages ([`PdfEncoder`]).
//!
//! A PDF places glyphs on pages and says nothing of words or paragraphs, so
//! those are worked out from where the glyphs are: lines close together are a
//! paragraph, text larger than the body a heading (the largest size level 1),
//! lines after a bullet or number a list, and fixed-width lines a code block.
//! Bold, italic and fixed-width text and web links are kept.
//!
//! Text is read in the order the pages show it, which common producers write
//! in reading order, columns included. Left out: images, drawings, and what a
//! tagged file marks as an artifact, such as page numbers and running heads.
//!
//! Tables come from the file's tags, from the lines drawn around cells, or from
//! rows of text whose columns line up. One that goes on over pages is one table.
//!
//! The scan for objects takes the place of the cross-reference table, so files
//! with a damaged table open too.

mod cmap;
mod content;
mod encoding;
mod file;
mod filter;
mod font;
mod glyphs;
mod helvetica;
mod image;
mod layout;
mod object;
mod tables;
mod tags;
mod typeset;
mod writer;

use std::collections::HashSet;

use primateria_core::{
    Confidence, DecodeContext, Decoder, Document, Error, Limits, Object, Probe, Result,
};

pub use writer::PdfEncoder;

use content::Reader;
use file::File;
use object::{Dict, Obj};

/// Readers accept a header anywhere in the first 1024 bytes.
const HEAD: usize = 1024;

/// `Certain` when the input starts with `%PDF-`, `Weak` when that comes later in the
/// first 1024 bytes.
#[derive(Debug, Default, Clone, Copy)]
pub struct PdfProbe;

fn header(input: &[u8]) -> Option<usize> {
    let head = &input[..input.len().min(HEAD)];
    head.windows(5).position(|w| w == b"%PDF-")
}

impl Probe for PdfProbe {
    fn probe(&self, input: &[u8]) -> Confidence {
        match header(input) {
            Some(0) => Confidence::Certain,
            Some(_) => Confidence::Weak,
            None => Confidence::No,
        }
    }
}

/// Decodes the text of every page.
///
/// Errors: `Corrupt("pdf: ...")` for a damaged file, also when only a part of
/// its text is missing; `UnsupportedFeature` for an encrypted file, a file
/// without text (scanned pages), a font that does not say which characters its
/// glyphs are, and vertical text. Decompressed data and text count together
/// against `check_input_len`, objects and glyphs against `check_data_nodes`.
#[derive(Debug, Default, Clone, Copy)]
pub struct PdfDecoder;

impl Decoder for PdfDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        header(input).ok_or(Error::Corrupt("pdf: no %PDF- header"))?;
        let file = File::open(input, limits)?;
        let text = read_pages(&file, limits)?;
        if text.lines.is_empty() {
            return Err(Error::UnsupportedFeature(
                "pdf: no text (scanned pages need OCR)",
            ));
        }
        let blocks = layout::blocks(text, limits)?;
        Ok(Object::Document(Document { blocks }))
    }
}

/// Walks the page tree in order. Pages inherit `Resources` from the nodes above.
fn read_pages(file: &File, limits: &Limits) -> Result<content::Text> {
    let mut reader = Reader::new(file, limits);
    let empty = Dict::new();
    let mut nodes = vec![(file.get(&file.catalog, "Pages"), &empty)];
    let mut seen = HashSet::new();
    while let Some((node, inherited)) = nodes.pop() {
        let dict = node.dict().ok_or(Error::Corrupt("pdf: missing page"))?;
        let resources = file.get(dict, "Resources").dict().unwrap_or(inherited);
        let Obj::Array(kids) = file.get(dict, "Kids") else {
            reader.page(dict, resources)?;
            continue;
        };
        if !seen.insert(std::ptr::from_ref(node)) {
            return Err(Error::Corrupt("pdf: page tree loops"));
        }
        let kids = kids.iter().rev().map(|kid| (file.resolve(kid), resources));
        nodes.extend(kids);
    }
    reader.finish()
}
