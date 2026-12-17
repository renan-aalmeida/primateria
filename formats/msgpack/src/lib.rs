#![deny(unsafe_code)]
//! Primateria MessagePack data format crate, per the MessagePack specification
//! (<https://github.com/msgpack/msgpack/blob/master/spec.md>).
//!
//! The input is exactly one MessagePack value. `nil`, booleans, integers,
//! floats, `str`, `bin`, arrays and maps map onto `Value` one to one: `bin` is
//! `Value::Bytes`, and a float32 widens to `f64` exactly. Map keys must be
//! `str`, as `Value::Map` keys are text. Extension types (the timestamp
//! included) are `UnsupportedFeature`.
//!
//! Encoding writes each value in its smallest form, as `msgpack.packb(value,
//! use_bin_type=True)` does in Python: the smallest integer type for the
//! value, every float as float64, `str` for text and `bin` for bytes. A
//! `DateTime` is written as a `str`.

mod decoder;
mod encoder;
mod probe;

pub use decoder::MsgpackDecoder;
pub use encoder::MsgpackEncoder;
pub use probe::MsgpackProbe;
