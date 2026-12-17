#![deny(unsafe_code)]
//! Primateria CSV data format crate: decode and encode RFC 4180 CSV
//! (<https://www.rfc-editor.org/rfc/rfc4180>).
//!
//! The delimiter is detected from the header line: the most frequent of `,`
//! `;` (the Excel default in Brazil) and tab outside quotes, ties going to `,`.
//! Decoding gives an `Array` of `Map`s keyed by the header, every value a
//! `String`: CSV has no types, so none are guessed. Encoding takes the same
//! shape and writes what Python's `csv.writer` writes with CRLF line endings;
//! nulls and nested values are `WouldLoseData`.
//!
//! TSV (`TsvDecoder`, `TsvEncoder`, `TsvProbe`) is the same with the
//! delimiter fixed to tab.

mod decoder;
mod encoder;
mod probe;
mod reader;

pub use decoder::{CsvDecoder, TsvDecoder};
pub use encoder::{CsvEncoder, TsvEncoder};
pub use probe::{CsvProbe, TsvProbe};
