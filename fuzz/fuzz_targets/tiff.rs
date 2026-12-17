#![no_main]

use libfuzzer_sys::fuzz_target;
use primateria_core::{DecodeContext, Decoder, Limits};
use primateria_format_tiff::TiffDecoder;

fuzz_target!(|data: &[u8]| {
    let _ = TiffDecoder.decode(data, &DecodeContext::new(&Limits::default()));
});
