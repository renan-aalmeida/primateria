#![deny(unsafe_code)]
//! Midas PNG format crate. Encoder only in this slice.

mod chunk;
mod crc;
mod encoder;
mod probe;

pub use encoder::{PngEncoder, PNG_SIGNATURE};
pub use probe::PngProbe;
