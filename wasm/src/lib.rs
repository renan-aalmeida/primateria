#![deny(unsafe_code)]
//! Primateria for the browser: `convert`, `probe`, `formats`, `targets`.
//!
//! Build: `cargo build -p primateria-wasm --target wasm32-unknown-unknown --release`
//!
//! Size-optimised:
//!
//! ```text
//! CARGO_PROFILE_RELEASE_OPT_LEVEL=z CARGO_PROFILE_RELEASE_LTO=true \
//! CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 CARGO_PROFILE_RELEASE_STRIP=true \
//! cargo build -p primateria-wasm --target wasm32-unknown-unknown --release
//! ```
//!
//! (A `[profile.release]` in this crate would be ignored: Cargo reads profiles only
//! from the workspace root, and changing the root profile is out of scope.)

mod convert;
mod wasm_api;

pub use convert::{convert_bytes, error_code, format_names, probe_bytes, target_names};
pub use wasm_api::{convert, formats, probe, targets};
