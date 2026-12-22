#![deny(unsafe_code)]
//! Primateria JSON data format crate: decode and encode JSON text, per RFC 8259
//! (<https://www.rfc-editor.org/rfc/rfc8259>).
//!
//! Decoding is strict: no comments, trailing commas, `NaN`/`Infinity`,
//! leading zeros or single quotes, and exactly one top-level value. Input is
//! UTF-8, or UTF-16 with a BOM; a UTF-8 BOM is skipped, and UTF-16 without
//! a BOM or UTF-32 is `UnsupportedFeature`. An integer
//! literal gives `Value::Int`, and `WouldLoseData` outside `i64`; a number
//! with a fraction or exponent gives `Value::Float`, and `WouldLoseData` past
//! the `f64` range. Duplicate keys are `Corrupt`. Nesting uses an explicit
//! stack, so deep input never recurses.
//!
//! JSON Lines (`jsonl`) lives here too: one JSON value per line, read as an
//! array of the lines' values and written one compact value per line.
//!
//! JSON5 (`json5`, <https://spec.json5.org>) does too, which also covers JSON
//! with comments (`.jsonc`).
//!
//! Encoding is byte-identical to Python's
//! `json.dumps(value, indent=2, ensure_ascii=False)` plus a final `\n`, with
//! floats written as Python's `repr`. `DateTime` is written as a string.

mod decoder;
mod encoder;
mod json5;
mod lines;
mod probe;

pub use decoder::JsonDecoder;
pub use encoder::JsonEncoder;
pub use json5::{Json5Decoder, Json5Encoder, Json5Probe};
pub use lines::{JsonlDecoder, JsonlEncoder, JsonlProbe};
pub use probe::JsonProbe;

/// JSON's four whitespace bytes (RFC 8259 section 2).
fn is_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}
