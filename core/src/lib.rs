#![deny(unsafe_code)]
//! Midas core: canonical image IR, format traits, registry and limits.

mod context;
mod error;
pub mod exif;
mod format;
mod ir;
mod limits;
mod options;
mod registry;
mod traits;
mod transform;

pub use context::DecodeContext;
pub use error::{Error, Result};
pub use format::FormatId;
pub use ir::{ColorSpace, Image, ImageBuffer, Metadata, Object, PixelFormat};
pub use limits::Limits;
pub use options::EncodeOptions;
pub use registry::Registry;
pub use traits::{Confidence, Decoder, Encoder, Probe};
pub use transform::apply_orientation;
