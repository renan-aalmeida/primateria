#![deny(unsafe_code)]
//! Midas ICO format crate: Windows icons (`.ico`) and cursors (`.cur`).

mod dir;
mod probe;

pub use probe::IcoProbe;
