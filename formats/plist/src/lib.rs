#![deny(unsafe_code)]
//! Primateria property list crate: Apple's `.plist`, XML (`xml1`) and binary
//! (`bplist00`), per Apple's PropertyList-1.0 DTD and CoreFoundation's binary
//! format.
//!
//! A dictionary is a map (its keys must be strings), an array or set a list,
//! and strings, integers, reals, booleans and data map onto `Value` one to
//! one. A date becomes an RFC 3339 `DateTime` in UTC, to the millisecond.
//! Binary-only kinds: null is null, a UID (NSKeyedArchiver) is
//! `UnsupportedFeature`.
//!
//! Encoding writes the XML form, as `plutil -convert xml1` and Python's
//! `plistlib.dumps` do. Property lists have no null: a null is
//! `WouldLoseData`.

mod base64;
mod binary;
mod encoder;
mod xml;

use primateria_core::text::decode_text_head;
use primateria_core::{Confidence, DecodeContext, Decoder, Object, Probe, Result};

pub use encoder::PlistEncoder;

const MAGIC: &[u8] = b"bplist00";

/// Decodes an XML or binary property list into `Object::Data`.
///
/// Errors: core's `check_input_len`, `check_data_depth` (each dictionary or
/// array) and `check_data_nodes` (each value) ones;
/// `UnsupportedFeature("plist: ...")` for a binary UID, a dictionary key that
/// is not a string, a 128-bit integer or a date outside years 0000 to 9999;
/// `Corrupt("plist: ...")` for a malformed XML document or binary layout.
#[derive(Debug, Default, Clone, Copy)]
pub struct PlistDecoder;

impl Decoder for PlistDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let value = if input.starts_with(MAGIC) {
            binary::decode(input, limits)?
        } else {
            xml::decode(input, limits)?
        };
        Ok(Object::Data(value))
    }
}

/// How much of the input the probe looks at.
const HEAD: usize = 1024;

#[derive(Debug, Default, Clone, Copy)]
pub struct PlistProbe;

impl Probe for PlistProbe {
    /// `Certain` for `bplist00`, or text whose first 1024 bytes hold
    /// `<!DOCTYPE plist` or `<plist` before any other element; `No` otherwise.
    /// Registered before XML, whose probe is also `Certain` for `<?xml`.
    fn probe(&self, input: &[u8]) -> Confidence {
        if input.starts_with(MAGIC) {
            return Confidence::Certain;
        }
        let Some(head) = decode_text_head(input, HEAD) else {
            return Confidence::No;
        };
        let mut rest = head.trim_start();
        loop {
            if let Some(after) = rest.strip_prefix("<?") {
                rest = after.split_once("?>").map_or("", |(_, r)| r).trim_start();
            } else if let Some(after) = rest.strip_prefix("<!--") {
                rest = after.split_once("-->").map_or("", |(_, r)| r).trim_start();
            } else {
                break;
            }
        }
        let plist = rest.starts_with("<!DOCTYPE plist")
            || rest
                .strip_prefix("<plist")
                .is_some_and(|after| after.starts_with([' ', '>', '/', '\t', '\n', '\r']));
        if plist {
            Confidence::Certain
        } else {
            Confidence::No
        }
    }
}
