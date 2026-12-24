#![no_main]

use libfuzzer_sys::fuzz_target;
use primateria_core::{DecodeContext, Decoder, Limits};
use primateria_format_font::Woff2Decoder;

fuzz_target!(|data: &[u8]| {
    // A few hundred bytes may unpack to all that the limit allows.
    let limits = Limits {
        max_input_bytes: 1 << 26,
        ..Limits::default()
    };
    let _ = Woff2Decoder.decode(data, &DecodeContext::new(&limits));
});
