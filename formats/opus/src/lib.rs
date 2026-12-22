#![deny(unsafe_code)]
//! Primateria Opus format crate: decode Ogg Opus (RFC 6716 with the changes of
//! RFC 8251, and RFC 7845), the format of WhatsApp voice messages and of most
//! `.opus` files.
//!
//! All of the codec is there: SILK for speech, CELT for music and the hybrid
//! of both, in every bandwidth and frame size, mono and stereo.
//!
//! `UnsupportedFeature`: more than 2 channels. Frames that are left out, as
//! some encoders do while nobody speaks, decode to silence.

mod allocate;
mod celt;
mod decoder;
mod fixed;
mod lpc;
mod packet;
mod probe;
mod range;
mod resample;
mod shape;
mod silk;
mod tables;

pub use decoder::OpusDecoder;
pub use probe::OpusProbe;
