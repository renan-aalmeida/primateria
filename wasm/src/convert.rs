// Pure conversion logic over `primateria::registry()`; native-tested, no wasm-bindgen.

use primateria::{EncodeOptions, Error, FormatId, Limits};

/// Converts `input` to the format named by `to`.
///
/// The target name is parsed with [`FormatId::from_name`] (case-insensitive,
/// accepts `jpg`/`tif`); an unknown name returns [`Error::UnsupportedFormat`].
/// `quality` (a JS number, whole and `1..=100`) and `background` (hex
/// `RRGGBB`) default to the encoder's own when `None`; invalid values return
/// [`Error::InvalidOption`]. `from`, parsed like `to`, forces the source
/// format and skips probing; `None` probes the input. `tables` lets a document become
/// data without what is not in its tables.
pub fn convert_bytes(
    input: &[u8],
    to: &str,
    quality: Option<f64>,
    background: Option<&str>,
    from: Option<&str>,
    tables: bool,
) -> primateria::Result<Vec<u8>> {
    let to = FormatId::from_name(to).ok_or(Error::UnsupportedFormat)?;
    let from = from
        .map(|name| FormatId::from_name(name).ok_or(Error::UnsupportedFormat))
        .transpose()?;
    let mut options = EncodeOptions::default().with_tables_only(tables);
    if let Some(quality) = quality {
        options = options.with_quality(quality_from_js(quality)?);
    }
    if let Some(hex) = background {
        let rgb =
            parse_hex_rgb(hex).ok_or(Error::InvalidOption("background must be RRGGBB hex"))?;
        options = options.with_background(rgb);
    }
    let registry = primateria::registry();
    match from {
        Some(from) => registry.convert_from(input, from, to, &Limits::default(), &options),
        None => registry.convert_with(input, to, &Limits::default(), &options),
    }
}

/// Checked as the raw JS number so nothing wraps on the way in (300 must not become 44).
/// The range check also rejects NaN and the infinities.
fn quality_from_js(quality: f64) -> primateria::Result<u8> {
    if (1.0..=100.0).contains(&quality) && quality.fract() == 0.0 {
        Ok(quality as u8)
    } else {
        Err(Error::InvalidOption("quality must be 1..=100"))
    }
}

/// `RRGGBB`, exactly six ASCII hex digits, either case.
fn parse_hex_rgb(hex: &str) -> Option<[u8; 3]> {
    // from_str_radix alone would accept a sign, as in "+f+f+f".
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    Some([channel(0)?, channel(2)?, channel(4)?])
}

/// Returns the canonical name of the probed format, or `None` if nothing matches.
/// `hint`, a format name or file extension, decides between text formats, which have
/// no signature; an unknown one is ignored.
pub fn probe_bytes(input: &[u8], hint: Option<&str>) -> Option<&'static str> {
    primateria::registry()
        .detect(input, hint.and_then(FormatId::from_name))
        .map(FormatId::as_str)
}

/// Returns the canonical names of the formats that a file of format `from` converts to,
/// itself included when it has an encoder. Empty for an unknown name.
pub fn target_names(from: &str) -> Vec<&'static str> {
    let registry = primateria::registry();
    let Some(from) = FormatId::from_name(from).filter(|id| registry.decoder(*id).is_some()) else {
        return Vec::new();
    };
    registry
        .formats()
        .into_iter()
        .filter(|to| registry.encoder(*to).is_some())
        .filter(|to| from.converts_to(*to))
        .map(FormatId::as_str)
        .collect()
}

/// Returns the canonical names of every format compiled into this build.
pub fn format_names() -> Vec<&'static str> {
    primateria::registry()
        .formats()
        .iter()
        .map(|id| id.as_str())
        .collect()
}

/// Returns the stable machine-readable code for a [`primateria::Error`].
///
/// Variants added to the non-exhaustive `Error` later map to `"other"`.
pub fn error_code(err: &primateria::Error) -> &'static str {
    match err {
        primateria::Error::UnsupportedFormat => "unsupported_format",
        primateria::Error::UnsupportedFeature(_) => "unsupported_feature",
        primateria::Error::Corrupt(_) => "corrupt",
        primateria::Error::LimitExceeded(_) => "limit_exceeded",
        primateria::Error::Io(_) => "io",
        primateria::Error::InvalidOption(_) => "invalid_option",
        primateria::Error::ClassMismatch { .. } => "class_mismatch",
        primateria::Error::WouldLoseData(_) => "would_lose_data",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_target_is_unsupported_format() {
        let err = convert_bytes(b"not an image", "xyz", None, None, None, false).unwrap_err();
        assert!(matches!(err, primateria::Error::UnsupportedFormat));
    }

    #[test]
    fn unknown_source_is_unsupported_format() {
        let err =
            convert_bytes(b"not an image", "png", None, None, Some("nope"), false).unwrap_err();
        assert!(matches!(err, primateria::Error::UnsupportedFormat));
    }

    #[test]
    fn error_code_maps_every_variant() {
        assert_eq!(
            error_code(&primateria::Error::UnsupportedFormat),
            "unsupported_format"
        );
        assert_eq!(
            error_code(&primateria::Error::UnsupportedFeature("x")),
            "unsupported_feature"
        );
        assert_eq!(error_code(&primateria::Error::Corrupt("x")), "corrupt");
        assert_eq!(
            error_code(&primateria::Error::LimitExceeded("x")),
            "limit_exceeded"
        );
        assert_eq!(
            error_code(&primateria::Error::Io(std::io::Error::other("x"))),
            "io"
        );
        assert_eq!(
            error_code(&primateria::Error::InvalidOption("x")),
            "invalid_option"
        );
        assert_eq!(
            error_code(&primateria::Error::ClassMismatch {
                from: primateria::Class::Image,
                to: primateria::Class::Audio
            }),
            "class_mismatch"
        );
        assert_eq!(
            error_code(&primateria::Error::WouldLoseData("x")),
            "would_lose_data"
        );
    }

    #[test]
    fn quality_from_js_takes_whole_numbers_1_to_100() {
        for quality in [1.0, 90.0, 100.0] {
            assert_eq!(quality_from_js(quality).unwrap(), quality as u8);
        }
        let rejected = [
            300.0,
            256.0,
            0.0,
            -1.0,
            50.5,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        for quality in rejected {
            let err = quality_from_js(quality).unwrap_err();
            assert!(
                matches!(err, Error::InvalidOption("quality must be 1..=100")),
                "{quality}: {err:?}"
            );
            assert_eq!(error_code(&err), "invalid_option");
        }
    }

    // Options are checked before decoding, so any input and feature set will do.
    #[test]
    fn quality_out_of_range_is_invalid_option() {
        for quality in [0.0, 101.0, 300.0, 50.5, f64::NAN] {
            let err = convert_bytes(b"not an image", "jpeg", Some(quality), None, None, false)
                .unwrap_err();
            assert!(
                matches!(err, Error::InvalidOption("quality must be 1..=100")),
                "{err:?}"
            );
            assert_eq!(error_code(&err), "invalid_option");
        }
    }

    #[test]
    fn malformed_background_is_invalid_option() {
        for hex in ["fff", "#ffffff", "+f+f+f", "gggggg", ""] {
            let err =
                convert_bytes(b"not an image", "jpeg", None, Some(hex), None, false).unwrap_err();
            assert!(
                matches!(err, Error::InvalidOption("background must be RRGGBB hex")),
                "{hex}: {err:?}"
            );
            assert_eq!(error_code(&err), "invalid_option");
        }
    }

    #[test]
    fn parses_hex_rgb_in_either_case() {
        assert_eq!(parse_hex_rgb("00fF80"), Some([0x00, 0xFF, 0x80]));
        assert_eq!(parse_hex_rgb("FFFFFF"), Some([255, 255, 255]));
    }

    #[cfg(feature = "png")]
    #[test]
    fn probe_png_signature() {
        let sig = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        assert_eq!(probe_bytes(&sig, None), Some("png"));
    }

    #[test]
    fn probe_garbage_is_none() {
        // Binary, not text: YAML claims any UTF-8 text.
        assert_eq!(probe_bytes(b"\xffnot an image\x00", None), None);
    }

    #[test]
    fn empty_input_is_unsupported_format() {
        let err = convert_bytes(b"", "png", None, None, None, false).unwrap_err();
        assert!(matches!(err, primateria::Error::UnsupportedFormat));
    }

    #[cfg(feature = "png")]
    #[test]
    fn format_names_has_png() {
        assert!(format_names().contains(&"png"));
    }
}
