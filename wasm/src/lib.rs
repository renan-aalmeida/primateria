#![deny(unsafe_code)]
//! Midas for the browser: `convert`, `probe`, `formats`.
//!
//! Build: `cargo build -p midas-wasm --target wasm32-unknown-unknown --release`
//!
//! Size-optimised:
//!
//! ```text
//! CARGO_PROFILE_RELEASE_OPT_LEVEL=z CARGO_PROFILE_RELEASE_LTO=true \
//! CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 CARGO_PROFILE_RELEASE_STRIP=true \
//! cargo build -p midas-wasm --target wasm32-unknown-unknown --release
//! ```
//!
//! (A `[profile.release]` in this crate would be ignored: Cargo reads profiles only
//! from the workspace root, and changing the root profile is out of scope.)

mod convert;
mod wasm_api;

pub use convert::{convert_bytes, error_code, format_names, probe_bytes};
pub use wasm_api::{convert, formats, probe};
