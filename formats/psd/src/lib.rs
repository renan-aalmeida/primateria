#![deny(unsafe_code)]
//! Primateria PSD crate: Adobe Photoshop documents (`.psd`, and `.psb` for
//! large documents), per Adobe's Photoshop File Formats Specification.
//!
//! Decoding reads the composite image every PSD carries after its layers (the
//! flattened picture Photoshop saves for other readers), not the layers
//! themselves: bitmap, grayscale, duotone (as grey), indexed and RGB at 1, 8
//! or 16 bits, raw or PackBits. Alpha is the first extra channel when the
//! layer count is negative, which is how the specification marks "this
//! channel is the composite's transparency"; other extra channels are saved
//! selections and are skipped. The ICC profile (resource 1039), EXIF (1058)
//! and resolution (1005) come along. CMYK, Lab, multichannel, 32-bit and
//! ZIP-compressed composites are `UnsupportedFeature`.
//!
//! Encoding writes a version 1 PSD, PackBits-compressed: `Gray8` in grayscale
//! mode, opaque images in RGB, and images with transparency in RGB with an
//! alpha channel plus one layer holding the same pixels, so Photoshop opens
//! them transparent rather than as an opaque background with a saved
//! selection.

mod decoder;
mod encoder;
mod packbits;

use primateria_core::{Confidence, Probe};

pub use decoder::PsdDecoder;
pub use encoder::PsdEncoder;

const SIGNATURE: &[u8; 4] = b"8BPS";

#[derive(Debug, Default, Clone, Copy)]
pub struct PsdProbe;

impl Probe for PsdProbe {
    /// `Certain` for `8BPS` followed by version 1 (PSD) or 2 (PSB); `No`
    /// otherwise.
    fn probe(&self, input: &[u8]) -> Confidence {
        if input.starts_with(SIGNATURE) && matches!(input.get(4..6), Some([0, 1 | 2])) {
            Confidence::Certain
        } else {
            Confidence::No
        }
    }
}
