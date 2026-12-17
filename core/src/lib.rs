#![deny(unsafe_code)]
//! Primateria core: canonical image, audio and data IR, format traits, registry
//! and limits.

mod audio;
mod context;
mod data;
mod document;
mod error;
pub mod exif;
mod format;
mod ir;
mod limits;
mod options;
mod registry;
pub mod text;
mod traits;
mod transform;

pub use audio::{Audio, AudioBuffer, AudioMeta, Samples};
pub use context::DecodeContext;
pub use data::Value;
pub use document::{Block, Document, Inline};
pub use error::{Error, Result};
pub use format::{Class, FormatId};
pub use ir::{ColorSpace, Image, ImageBuffer, Metadata, Object, PixelFormat};
pub use limits::Limits;
pub use options::{EncodeOptions, Subsampling};
pub use registry::Registry;
pub use traits::{Confidence, Decoder, Encoder, Probe};
pub use transform::apply_orientation;
