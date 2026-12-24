#![deny(unsafe_code)]
//! Primateria AVIF crate: decodes still images that are coded as AV1. It does not
//! write them.
//!
//! Some companies claim patents on AV1: see the README before you ship a program
//! with this crate.

mod av1;
mod color;
mod decoder;
mod probe;

pub use decoder::AvifDecoder;
pub use probe::AvifProbe;
