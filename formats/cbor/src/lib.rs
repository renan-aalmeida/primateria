#![deny(unsafe_code)]
//! Primateria CBOR data format crate, per RFC 8949
//! (<https://www.rfc-editor.org/rfc/rfc8949>).
//!
//! The input is exactly one CBOR data item, definite or indefinite length.
//! Integers, floats (half, single and double), text and byte strings, arrays,
//! maps, `false`, `true` and `null` map onto `Value`; a byte string is
//! `Value::Bytes`. Map keys must be text strings, as `Value::Map` keys are
//! text. Tag 0 (an RFC 3339 date-time) is `Value::DateTime` and the
//! self-describe tag 55799 is skipped; other tags, `undefined` and other
//! simple values are `UnsupportedFeature`.
//!
//! Encoding writes definite lengths in their shortest form, every float as a
//! double, and a `DateTime` as tag 0 when it is a full RFC 3339 date-time with
//! an offset, else as text.

mod datetime;
mod decoder;
mod encoder;
mod probe;

pub use decoder::CborDecoder;
pub use encoder::CborEncoder;
pub use probe::CborProbe;
