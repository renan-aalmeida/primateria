#![deny(unsafe_code)]
//! Primateria AsciiDoc crate: `.adoc` as a `Document`, both ways, following
//! the language as Asciidoctor reads it
//! (<https://docs.asciidoctor.org/asciidoc/latest/>).
//!
//! What the document model has no place for is laid out with what it has: a
//! block's title is a paragraph before it, an admonition starts with its label
//! in bold, a description list is a bullet list with the terms in bold, and
//! example, sidebar and open blocks give the blocks inside. Marks for
//! highlight, superscript and subscript, anchors, comments and the table of
//! contents are left out; so are column widths and cell styles of tables.
//! Text stays as typed: `--`, `...`, `(C)` and straight quotes are not turned
//! into other characters.

mod blocks;
mod encoder;
mod inlines;

use primateria_core::text::{decode_text, decode_text_head, InvalidText};
use primateria_core::{Confidence, DecodeContext, Decoder, Document, Error, Object, Probe, Result};

pub use encoder::AdocEncoder;

/// `Weak` for any text, as Markdown's probe: only a name (`.adoc`,
/// `.asciidoc`) or `--from adoc` picks it.
#[derive(Debug, Default, Clone, Copy)]
pub struct AdocProbe;

impl Probe for AdocProbe {
    fn probe(&self, input: &[u8]) -> Confidence {
        match decode_text_head(input, 1024) {
            Some(text) if !text.contains('\0') && !text.trim().is_empty() => Confidence::Weak,
            _ => Confidence::No,
        }
    }
}

/// Decodes a document: section titles, paragraphs, lists of every kind,
/// delimited blocks, tables, links, images and text formatting. Attributes
/// (`{name}`) are replaced and `ifdef` and `ifndef` followed, with only the
/// attributes the document sets; a cross reference without text shows its
/// target.
///
/// Errors: `UnsupportedFeature` for `include` (the other file is not here),
/// `ifeval` and tables of CSV; `Corrupt` for text that is not UTF-8, or UTF-16
/// with a BOM; core's limits, `check_data_depth` for blocks in blocks and
/// `check_data_nodes` for blocks and cells.
#[derive(Debug, Default, Clone, Copy)]
pub struct AdocDecoder;

impl Decoder for AdocDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        ctx.limits().check_input_len(input.len())?;
        let text = decode_text(input).map_err(|bad| {
            Error::Corrupt(match bad {
                InvalidText::Utf8 => "adoc: invalid UTF-8",
                InvalidText::Utf16 => "adoc: invalid UTF-16",
            })
        })?;
        let blocks = blocks::document(&text, ctx.limits())?;
        Ok(Object::Document(Document { blocks }))
    }
}
