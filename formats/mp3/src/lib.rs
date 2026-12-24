#![deny(unsafe_code)]
//! Primateria MP3 format crate: decodes MPEG-1, MPEG-2 (LSF) and MPEG-2.5 Layer
//! III audio, per ISO/IEC 11172-3 and 13818-3, and encodes the three, each at
//! its own sample rates, with a constant bitrate (see `Mp3Encoder` for what it leaves out).
//!
//! Decoding covers mono, stereo, dual channel and joint stereo (M/S and
//! intensity, with the MPEG-2 intensity rules), long, short and mixed
//! blocks, CRC-protected frames (the CRC is skipped), the bit reservoir,
//! ID3v2/ID3v1/APEv2 tags, Xing/Info/VBRI header frames and LAME gapless
//! trimming. Output is `Samples::I16`, computed in `f32`, scaled by 32768,
//! rounded half away from zero and clipped (ffmpeg rounds ties to even);
//! the oracle tests hold it to 80 dB SNR against ffmpeg with the same
//! sample count.
//!
//! Where the standard leaves room, the decoder follows ffmpeg 6.0, the
//! oracle: mixed-block boundaries, the regions of switched windows, the
//! scalefactor reused by the top intensity band, and the gapless rule.
//! LSF intensity positions equal to their field's maximum are illegal, as
//! the standard says (ffmpeg only rejects positions of 16 and up).
//!
//! Layer I/II and free-format streams are `UnsupportedFeature`, as is a
//! change of sample rate or channel count mid-stream.

mod analysis;
mod antialias;
mod bands;
mod bits;
mod decoder;
mod encoder;
mod header;
mod huffman;
mod huffman_tables;
mod imdct;
mod layer3;
mod probe;
mod quantize;
mod reorder;
mod requantize;
mod scalefactors;
mod sideinfo;
mod stereo;
mod stream;
mod synth;
mod tags;

pub use decoder::Mp3Decoder;
pub use encoder::{Mp3Encoder, DEFAULT_BITRATE};
pub use probe::Mp3Probe;
