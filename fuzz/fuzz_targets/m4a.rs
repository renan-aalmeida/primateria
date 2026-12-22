#![no_main]

use libfuzzer_sys::fuzz_target;
use primateria_core::{DecodeContext, Decoder, Limits};
use primateria_format_mp4::M4aDecoder;

fuzz_target!(|data: &[u8]| {
    let _ = M4aDecoder.decode(data, &DecodeContext::new(&Limits::default()));
});
