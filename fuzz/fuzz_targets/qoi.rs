#![no_main]

use libfuzzer_sys::fuzz_target;
use primateria_core::{DecodeContext, Decoder, Limits};
use primateria_format_qoi::QoiDecoder;

fuzz_target!(|data: &[u8]| {
    let _ = QoiDecoder.decode(data, &DecodeContext::new(&Limits::default()));
});
