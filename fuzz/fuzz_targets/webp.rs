#![no_main]

use libfuzzer_sys::fuzz_target;
use midas_core::{Decoder, Limits};
use midas_format_webp::WebpDecoder;

fuzz_target!(|data: &[u8]| {
    let _ = WebpDecoder.decode(data, &Limits::default());
});
