#![deny(unsafe_code)]
//! Primateria vobject crate: contacts (vCard, `.vcf`, RFC 6350, 2426 and
//! version 2.1) and calendars (iCalendar, `.ics`, RFC 5545) as data, a list
//! of flat maps, so either converts to and from CSV, JSON or a spreadsheet.
//!
//! Each contact or event is a map from property to value, both text. The key
//! is the property as the file has it: its name in capitals, then its
//! parameters (`FN`, `TEL;TYPE=CELL`, `DTSTART;TZID=America/Sao_Paulo`); a
//! second property with the same key adds `#2`, a third `#3`. Every map has
//! every key, `""` where the entry has no such property, so the list is a
//! table.
//!
//! The value of a property that holds one text (`FN`, `NOTE`, `SUMMARY`) is
//! that text. Any other value is as the file has it, where `;` separates
//! parts and `,` items (`N` is `Lima;Ana;;;`), and `\;`, `\,` and `\n` stand
//! for the characters themselves.

mod calendar;
mod card;
mod line;

pub use calendar::{IcsDecoder, IcsEncoder, IcsProbe};
pub use card::{VcfDecoder, VcfEncoder, VcfProbe};
