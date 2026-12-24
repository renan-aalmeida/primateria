#![deny(unsafe_code)]
#![warn(missing_docs)]
//! Primateria core: the image, audio, data, document and font IR, the format
//! traits, the registry and the limits. Most code uses it through the `primateria`
//! facade crate, which re-exports it and registers every format.

pub mod adts;
mod audio;
pub mod base64;
mod context;
mod data;
pub mod datetime;
mod document;
pub mod entities;
mod error;
pub mod exif;
mod font;
mod format;
pub mod g711;
pub mod heif;
mod ir;
mod limits;
pub mod mdct;
pub mod ogg;
mod options;
pub mod picture;
mod records;
mod registry;
mod sequence;
pub mod table;
pub mod tags;
pub mod text;
mod traits;
mod transform;

pub use audio::{Audio, AudioBuffer, AudioMeta, Samples};
pub use context::DecodeContext;
pub use data::Value;
pub use document::{Align, Block, Document, Inline, Slot, Span, Table};
pub use error::{Error, Result};
pub use font::Font;
pub use format::{Class, FormatId};
pub use ir::{ColorSpace, Image, ImageBuffer, Metadata, Object, PixelFormat};
pub use limits::Limits;
pub use options::{EncodeOptions, Subsampling};
pub use registry::Registry;
pub use sequence::{Animation, Canvas, Dispose, Frame, Sequence};
pub use traits::{Confidence, Decoder, Encoder, Probe};
pub use transform::apply_orientation;
