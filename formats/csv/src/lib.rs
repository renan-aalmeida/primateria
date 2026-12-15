#![deny(unsafe_code)]
//! Midas CSV data format crate: decode RFC 4180 CSV
//! (<https://www.rfc-editor.org/rfc/rfc4180>).
//!
//! The delimiter is detected from the header line: the most frequent of `,`
//! `;` (the Excel default in Brazil) and tab outside quotes, ties going to `,`.
//! Decoding gives an `Array` of `Map`s keyed by the header, every value a
//! `String`: CSV has no types, so none are guessed.

mod decoder;
mod probe;
mod reader;

pub use decoder::CsvDecoder;
pub use probe::CsvProbe;
