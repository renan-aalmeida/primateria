#![no_main]

use libfuzzer_sys::fuzz_target;
use primateria_core::{DecodeContext, Decoder, Limits};
use primateria_format_bson::BsonDecoder;

fuzz_target!(|data: &[u8]| {
    let _ = BsonDecoder.decode(data, &DecodeContext::new(&Limits::default()));
});
