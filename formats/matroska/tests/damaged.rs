//! Files cut short or with a wrong bit, up to where a codec's decoder would
//! come in: the codecs' crates test their own.

use primateria_core::{DecodeContext, Decoder, Error, Limits};
use primateria_format_matroska::MatroskaDecoder;

fn decode(file: &[u8]) -> Result<(), Error> {
    let limits = Limits::default();
    let context = DecodeContext::new(&limits);
    MatroskaDecoder.decode(file, &context).map(|_| ())
}

#[test]
fn damaged_files_do_not_panic() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
    let mut files = 0;
    for entry in std::fs::read_dir(folder).expect("fixtures") {
        let path = entry.expect("fixture").path();
        if path.extension().is_some_and(|e| e == "raw") {
            continue;
        }
        files += 1;
        let mut file = std::fs::read(&path).expect("fixture");
        // Whole, it gets as far as a codec, which is not here.
        let error = decode(&file).expect_err("no codec");
        let silent = path.ends_with("silent.webm");
        assert_eq!(
            matches!(error, Error::Corrupt(_)),
            silent,
            "{path:?}: {error}"
        );
        for len in 0..file.len() {
            assert!(decode(&file[..len]).is_err());
        }
        for at in 0..file.len() {
            // Past the headers it is mostly sound, which changes nothing here.
            let bits = if at < 700 { 0..8 } else { at % 8..at % 8 + 1 };
            for bit in bits {
                file[at] ^= 1 << bit;
                assert!(decode(&file).is_err());
                file[at] ^= 1 << bit;
            }
        }
    }
    assert_eq!(files, 13);
}
