//! VP8 key-frame decoder (RFC 6386), the payload of a `VP8 ` chunk.

mod bool_decoder;
mod header;
mod idct;
mod loop_filter;
mod predict;
mod tables;
