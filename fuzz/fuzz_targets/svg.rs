#![no_main]

use libfuzzer_sys::fuzz_target;
use primateria_core::{DecodeContext, Decoder, Limits};
use primateria_format_svg::SvgDecoder;

fuzz_target!(|data: &[u8]| {
    // A few bytes can ask for the largest image there may be, which takes too
    // long to draw here.
    let limits = Limits {
        max_pixels: 1 << 20,
        ..Limits::default()
    };
    let _ = SvgDecoder.decode(data, &DecodeContext::new(&limits));
});
