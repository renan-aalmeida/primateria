#![deny(unsafe_code)]
//! Primateria PCX crate: ZSoft Paintbrush images, per the ZSoft PCX
//! Technical Reference (version 5).
//!
//! Decoding reads every layout the reference and its writers use: 1, 2, 4 or
//! 8 bits in one plane (1-bit is black and white, 2 and 4-bit use the
//! header's 16-colour palette, 8-bit the 256-colour VGA palette at the end of
//! the file), 1-bit in 2 to 4 planes (EGA, header palette), and 8-bit in 3
//! (RGB) or 4 (RGBA) planes; run-length encoded or raw. Palette images come
//! out `Gray8` when every colour they use is grey, else `Rgb8`. The header's
//! DPI is kept only when both values are equal and at least 10: ffmpeg
//! writes the pixel aspect ratio there and early writers the screen size.
//!
//! Encoding writes version 5, run-length encoded: `Gray8` as 8-bit with a
//! grey VGA palette, everything else as 24-bit RGB in 3 planes, with any
//! alpha composited onto `EncodeOptions::background` (PCX readers do not
//! agree on a 4th plane).

mod decoder;
mod encoder;
mod header;

use primateria_core::{Confidence, Probe};

pub use decoder::PcxDecoder;
pub use encoder::PcxEncoder;

#[derive(Debug, Default, Clone, Copy)]
pub struct PcxProbe;

impl Probe for PcxProbe {
    /// `Certain` for a 128-byte header the decoder accepts (manufacturer 10,
    /// a known version, encoding, depth and plane count, and a scan line
    /// long enough for the width); `No` otherwise. The many fixed fields make
    /// a chance match unlikely even without a longer magic.
    fn probe(&self, input: &[u8]) -> Confidence {
        if header::parse(input).is_ok() {
            Confidence::Certain
        } else {
            Confidence::No
        }
    }
}
