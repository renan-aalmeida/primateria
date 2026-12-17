#![no_main]

use libfuzzer_sys::fuzz_target;
use primateria_core::{DecodeContext, Decoder, Limits};
use primateria_format_xml::XmlDecoder;

fuzz_target!(|data: &[u8]| {
    let _ = XmlDecoder.decode(data, &DecodeContext::new(&Limits::default()));
});
