#![deny(unsafe_code)]
//! Primateria BSON data format crate, per the BSON 1.1 specification
//! (<https://bsonspec.org/spec.html>).
//!
//! The input is one BSON document, which decodes to a map, or several back to
//! back, as `mongodump` writes a collection, which decode to a list of maps
//! (an empty input is an empty list). Doubles, strings, documents, arrays,
//! binary data, booleans, null, 32- and 64-bit integers map onto `Value` one to
//! one. An ObjectId becomes its 24 hexadecimal digits, a UTC datetime an RFC
//! 3339 `DateTime` (`2024-05-01T12:00:00.250Z`), a timestamp its 64-bit value,
//! and the deprecated undefined and symbol types null and a string. Decimal128,
//! regular expressions, JavaScript code, DBPointer and min/max keys are
//! `UnsupportedFeature`.
//!
//! Encoding takes a map, or a list of maps (one document each). Integers that
//! fit are int32, others int64; a `DateTime` with a time zone and at most
//! millisecond precision is a UTC datetime, any other a string.

mod datetime;
mod decoder;
mod encoder;
mod probe;

pub use decoder::BsonDecoder;
pub use encoder::BsonEncoder;
pub use probe::BsonProbe;
