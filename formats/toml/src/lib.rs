#![deny(unsafe_code)]
//! Primateria TOML data format crate: decode and encode TOML 1.0
//! (<https://toml.io/en/v1.0.0>).
//!
//! Decoding gives a `Value::Map` whose keys keep source order. Every TOML 1.0
//! rule is checked: duplicate keys, tables defined twice, inline tables and
//! static arrays extended later, bad escapes, integers outside i64 and
//! invalid dates are all `Corrupt`. Datetimes become `Value::DateTime` with
//! `T` between date and time and an uppercase `Z`; the rest of the text,
//! fractional seconds included, is kept as written.
//!
//! Encoding writes a `Value::Map` so that it decodes back to the same value:
//! key order is kept by writing a map inline unless it belongs to the
//! trailing run of map-valued keys of its table, which become `[table]` and
//! `[[array]]` sections. `Null`, and a top level that is not a map, are
//! `WouldLoseData`.
//!
//! The oracle is Python's `tomllib`; see `fixtures.py`.

mod datetime;
mod decoder;
mod encoder;
mod numbers;
mod probe;
mod strings;
mod table;

pub use decoder::TomlDecoder;
pub use encoder::TomlEncoder;
pub use probe::TomlProbe;
