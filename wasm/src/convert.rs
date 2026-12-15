// Pure conversion logic over `midas::registry()`; native-tested, no wasm-bindgen.

use midas::{Error, FormatId};

/// Converts `input` to the format named by `to`.
///
/// The target name is parsed with [`FormatId::from_name`] (case-insensitive,
/// accepts `jpg`/`tif`); an unknown name returns [`Error::UnsupportedFormat`].
pub fn convert_bytes(input: &[u8], to: &str) -> midas::Result<Vec<u8>> {
    let to = FormatId::from_name(to).ok_or(Error::UnsupportedFormat)?;
    midas::registry().convert(input, to)
}

/// Returns the canonical name of the probed format, or `None` if nothing matches.
pub fn probe_bytes(input: &[u8]) -> Option<&'static str> {
    midas::registry().probe(input).map(FormatId::as_str)
}

/// Returns the canonical names of every format compiled into this build.
pub fn format_names() -> Vec<&'static str> {
    midas::registry()
        .formats()
        .iter()
        .map(|id| id.as_str())
        .collect()
}

/// Returns the stable machine-readable code for a [`midas::Error`].
///
/// Variants added to the non-exhaustive `Error` later map to `"other"`.
pub fn error_code(err: &midas::Error) -> &'static str {
    match err {
        midas::Error::UnsupportedFormat => "unsupported_format",
        midas::Error::UnsupportedFeature(_) => "unsupported_feature",
        midas::Error::Corrupt(_) => "corrupt",
        midas::Error::LimitExceeded(_) => "limit_exceeded",
        midas::Error::Io(_) => "io",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_target_is_unsupported_format() {
        let err = convert_bytes(b"not an image", "xyz").unwrap_err();
        assert!(matches!(err, midas::Error::UnsupportedFormat));
    }

    #[test]
    fn error_code_maps_every_variant() {
        assert_eq!(
            error_code(&midas::Error::UnsupportedFormat),
            "unsupported_format"
        );
        assert_eq!(
            error_code(&midas::Error::UnsupportedFeature("x")),
            "unsupported_feature"
        );
        assert_eq!(error_code(&midas::Error::Corrupt("x")), "corrupt");
        assert_eq!(
            error_code(&midas::Error::LimitExceeded("x")),
            "limit_exceeded"
        );
        assert_eq!(
            error_code(&midas::Error::Io(std::io::Error::other("x"))),
            "io"
        );
    }

    #[cfg(feature = "png")]
    #[test]
    fn probe_png_signature() {
        let sig = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        assert_eq!(probe_bytes(&sig), Some("png"));
    }

    #[test]
    fn probe_garbage_is_none() {
        assert_eq!(probe_bytes(b"not an image"), None);
    }

    #[test]
    fn empty_input_is_unsupported_format() {
        let err = convert_bytes(b"", "png").unwrap_err();
        assert!(matches!(err, midas::Error::UnsupportedFormat));
    }

    #[cfg(feature = "png")]
    #[test]
    fn format_names_has_png() {
        assert!(format_names().contains(&"png"));
    }
}
