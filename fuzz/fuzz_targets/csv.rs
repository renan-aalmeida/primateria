#![no_main]

use libfuzzer_sys::fuzz_target;
use primateria_core::{DecodeContext, Decoder, Limits};
use primateria_format_csv::CsvDecoder;

fuzz_target!(|data: &[u8]| {
    let _ = CsvDecoder.decode(data, &DecodeContext::new(&Limits::default()));
});
