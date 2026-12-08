#![no_main]

use libfuzzer_sys::fuzz_target;
use midas_core::{Decoder, Limits};
use midas_format_png::PngDecoder;

fuzz_target!(|data: &[u8]| {
    let _ = PngDecoder.decode(data, &Limits::default());
});
