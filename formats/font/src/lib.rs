#![deny(unsafe_code)]
#![warn(missing_docs)]
//! Primateria font crate: TTF and OTF, WOFF and WOFF2.
//!
//! The three hold the same tables and differ in how they are compressed: not at all, each
//! with zlib, or all together with Brotli. The tables go from one to another as they are;
//! outlines never change between TrueType and CFF.

mod brotli;
mod bytes;
mod glyf;
mod sfnt;
mod woff;
mod woff2;

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Object, Probe, Result,
};

/// Recognises TTF and OTF files.
#[derive(Debug, Default, Clone, Copy)]
pub struct TtfProbe;

impl Probe for TtfProbe {
    /// `Certain` for the first bytes of a font and a number of tables below 256, which text
    /// cannot look like, and for a collection, which decodes to `UnsupportedFeature`.
    fn probe(&self, input: &[u8]) -> Confidence {
        certain_if(match input {
            [a, b, c, d, 0, tables, ..] => {
                let flavor = [*a, *b, *c, *d];
                flavor == *sfnt::COLLECTION || sfnt::check_flavor(flavor).is_ok() && *tables > 0
            }
            _ => false,
        })
    }
}

/// Recognises WOFF files.
#[derive(Debug, Default, Clone, Copy)]
pub struct WoffProbe;

impl Probe for WoffProbe {
    /// `Certain` for `wOFF`.
    fn probe(&self, input: &[u8]) -> Confidence {
        certain_if(input.starts_with(woff::MAGIC))
    }
}

/// Recognises WOFF2 files.
#[derive(Debug, Default, Clone, Copy)]
pub struct Woff2Probe;

impl Probe for Woff2Probe {
    /// `Certain` for `wOF2`.
    fn probe(&self, input: &[u8]) -> Confidence {
        certain_if(input.starts_with(woff2::MAGIC))
    }
}

fn certain_if(is_font: bool) -> Confidence {
    match is_font {
        true => Confidence::Certain,
        false => Confidence::No,
    }
}

/// Decodes TTF and OTF. Checksums are not checked, as no browser or system does.
///
/// Errors: `UnsupportedFeature` for a collection (TTC); `Corrupt` for a cut file, one without
/// tables or with two of the same name; `LimitExceeded` when the file, or its tables
/// together, are larger than `max_input_bytes`.
#[derive(Debug, Default, Clone, Copy)]
pub struct TtfDecoder;

impl Decoder for TtfDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        ctx.limits().check_input_len(input.len())?;
        sfnt::read(input, ctx.limits()).map(Object::Font)
    }
}

/// Decodes WOFF. Its metadata and private data, which are not part of the font, are left out.
///
/// Errors: as with [`TtfDecoder`], and `Corrupt` for a table that does not decompress to the
/// size the file gives.
#[derive(Debug, Default, Clone, Copy)]
pub struct WoffDecoder;

impl Decoder for WoffDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        ctx.limits().check_input_len(input.len())?;
        woff::read(input, ctx.limits()).map(Object::Font)
    }
}

/// Decodes WOFF2, undoing the transforms of `glyf`, `loca` and `hmtx`. Metadata and private
/// data are left out, as with [`WoffDecoder`].
///
/// Errors: as with [`TtfDecoder`], and `Corrupt` for data that does not decompress to the size
/// the file gives, and for a transform that is not known or does not fit the other tables.
#[derive(Debug, Default, Clone, Copy)]
pub struct Woff2Decoder;

impl Decoder for Woff2Decoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        ctx.limits().check_input_len(input.len())?;
        woff2::read(input, ctx.limits()).map(Object::Font)
    }
}

/// Writes TTF, or OTF for a font with CFF outlines, with new checksums. Leaves out `DSIG`: it
/// signs the bytes of the file that the font was in.
///
/// Errors: `ClassMismatch` for an `Object` that is not a font; `LimitExceeded` for a font that
/// takes more than 2 GB.
#[derive(Debug, Default, Clone, Copy)]
pub struct TtfEncoder;

impl Encoder for TtfEncoder {
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        sfnt::write(obj.font()?)
    }
}

/// Writes WOFF, with what [`TtfEncoder`] says about checksums, `DSIG` and errors.
#[derive(Debug, Default, Clone, Copy)]
pub struct WoffEncoder;

impl Encoder for WoffEncoder {
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        woff::write(obj.font()?)
    }
}

/// Writes WOFF2, with what [`TtfEncoder`] says about checksums, `DSIG` and errors. Glyphs may
/// come back in fewer bytes, with the same outlines and instructions, and bit 11 of the flags
/// in `head` is set, as the format asks.
#[derive(Debug, Default, Clone, Copy)]
pub struct Woff2Encoder;

impl Encoder for Woff2Encoder {
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        woff2::write(obj.font()?)
    }
}
