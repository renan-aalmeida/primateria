#![deny(unsafe_code)]
//! Primateria Ogg Vorbis audio, decode only format crate, per the Vorbis I
//! specification (<https://xiph.org/vorbis/doc/Vorbis_I_spec.html>) and RFC
//! 3533 (Ogg).
//!
//! Decoding reads the first logical bitstream of an Ogg file: pages are
//! CRC-checked, packets may span pages, pages of other multiplexed streams
//! are skipped and a chained file is `UnsupportedFeature("vorbis: chained Ogg
//! streams")`. Vorbis I is decoded in full except floor type 0, which no
//! encoder in use writes: `UnsupportedFeature("vorbis: floor 0")`.
//!
//! The output is interleaved `Samples::I16` in WAV/SMPTE channel order (3 to
//! 8 channels are reordered from the Vorbis order, as ffmpeg does), with the
//! same sample count as `ffmpeg -i x.ogg -f s16le`: ffmpeg's end trim by
//! granule position, and no start trim (see `decoder::output_frames`).

mod bits;
mod codebook;
mod decoder;
mod floor;
mod header;
mod mapping;
mod mdct;
mod ogg;
mod probe;
mod residue;
mod window;

pub use decoder::VorbisDecoder;
pub use probe::VorbisProbe;
