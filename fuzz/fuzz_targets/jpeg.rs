#![no_main]

use libfuzzer_sys::fuzz_target;
use midas_core::{DecodeContext, Decoder, Limits};
use midas_format_jpeg::JpegDecoder;

fuzz_target!(|data: &[u8]| {
    let _ = JpegDecoder.decode(data, &DecodeContext::new(&Limits::default()));
});
