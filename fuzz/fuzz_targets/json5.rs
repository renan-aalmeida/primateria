#![no_main]

use libfuzzer_sys::fuzz_target;
use primateria_core::{DecodeContext, Decoder, Limits};
use primateria_format_json::Json5Decoder;

fuzz_target!(|data: &[u8]| {
    let _ = Json5Decoder.decode(data, &DecodeContext::new(&Limits::default()));
});
