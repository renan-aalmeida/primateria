#![no_main]

use libfuzzer_sys::fuzz_target;
use midas_core::{DecodeContext, Decoder, Limits};
use midas_format_mp3::Mp3Decoder;

fuzz_target!(|data: &[u8]| {
    let _ = Mp3Decoder.decode(data, &DecodeContext::new(&Limits::default()));
});
