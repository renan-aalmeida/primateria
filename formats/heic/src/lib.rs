#![deny(unsafe_code)]
//! Primateria HEIC crate: decodes the photos that phones store as HEVC still
//! images. It does not write them.
//!
//! HEVC is covered by patents that are still in force: see the README before
//! you ship a program with this crate.

mod color;
mod container;
mod decoder;
mod hevc;
mod probe;

pub use decoder::HeicDecoder;
pub use probe::HeicProbe;
