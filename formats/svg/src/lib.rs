#![deny(unsafe_code)]
//! Primateria SVG format crate: draws an SVG image as pixels.
//!
//! The image has the size of the root's `width` and `height`, or else of its
//! `viewBox`, one pixel per unit, and what nothing is drawn on is transparent.
//! Edges are antialiased by the exact area of each pixel that a shape covers.
//!
//! Drawn: paths and basic shapes with fill and stroke (caps, joins, dashes),
//! transforms, linear and radial gradients, opacity, `clipPath`, `mask`, `use`
//! and `symbol`, nested `svg`, PNG, JPEG, GIF, WebP, BMP and SVG images inside
//! the file as base64, and style sheets with simple selectors. Animations show
//! the state without them.
//!
//! `UnsupportedFeature`, rather than an image with something missing: text,
//! which needs a font, filters, patterns, markers, blend modes, embedded HTML,
//! linked images and scripts.

mod css;
mod dom;
mod geometry;
mod paint;
mod raster;
mod render;
mod stroke;
mod style;
mod values;

use primateria_core::text::{decode_text_head, decode_text_or_windows_1252};
use primateria_core::{Confidence, DecodeContext, Decoder, Error, Object, Probe, Result};

/// How much of the file is searched for the root element.
const HEAD: usize = 4096;

/// Recognizes XML whose root element is `svg`.
pub struct SvgProbe;

impl Probe for SvgProbe {
    /// `Certain` when the first element in the first 4 KiB is `svg`, whatever
    /// its prefix.
    fn probe(&self, input: &[u8]) -> Confidence {
        let Some(head) = decode_text_head(input, HEAD) else {
            return Confidence::No;
        };
        let mut rest = head.trim_start();
        loop {
            let close = if rest.starts_with("<?") {
                "?>"
            } else if rest.starts_with("<!--") {
                "-->"
            } else if rest.starts_with("<!") {
                // The entities that Illustrator declares are inside brackets.
                match rest.find(['[', '>']) {
                    Some(at) if rest.as_bytes()[at] == b'[' => "]>",
                    _ => ">",
                }
            } else {
                break;
            };
            let Some((_, after)) = rest.split_once(close) else {
                return Confidence::No;
            };
            rest = after.trim_start();
        }
        let end = rest.find(|c: char| c.is_ascii_whitespace() || matches!(c, '>' | '/'));
        let name = rest.strip_prefix('<').and(end).map(|end| &rest[1..end]);
        let name = name.map(|name| name.rsplit(':').next().unwrap_or(name));
        if name == Some("svg") {
            Confidence::Certain
        } else {
            Confidence::No
        }
    }
}

/// Draws an SVG file into an `Rgba8` image.
pub struct SvgDecoder;

impl Decoder for SvgDecoder {
    /// `Corrupt("svg: ...")` for malformed XML or a root that is not `svg`;
    /// `UnsupportedFeature("svg: ...")` for what this crate does not draw;
    /// `LimitExceeded` for an image, a nesting or an amount of drawing past the
    /// limits. Attributes that mean nothing are ignored, as in browsers.
    fn decode<'i>(&self, input: &'i [u8], ctx: &DecodeContext<'_>) -> Result<Object<'i>> {
        ctx.limits().check_input_len(input.len())?;
        let text =
            decode_text_or_windows_1252(input).map_err(|_| Error::Corrupt("svg: not text"))?;
        let mut nodes = dom::parse(&text, ctx.limits())?;
        if nodes[0].name != "svg" {
            return Err(Error::Corrupt("svg: root element"));
        }
        render::render(&mut nodes, ctx).map(Object::Image)
    }
}
