//! Deflate decode through `miniz_oxide`, bounded by the strip size.

use primateria_core::{Error, Result};

/// Compression 8 and the legacy 32946 share this codec.
///
/// A stream that produces more than `expected` bytes keeps the partial buffer
/// (`TINFLStatus::HasMoreOutput`) and ignores the excess; anything else is
/// `Corrupt("tiff: deflate")`.
pub(crate) fn decode(input: &[u8], expected: usize) -> Result<Vec<u8>> {
    match miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(input, expected) {
        Ok(out) => Ok(out),
        Err(error) if error.status == miniz_oxide::inflate::TINFLStatus::HasMoreOutput => {
            Ok(error.output)
        }
        Err(_) => Err(Error::Corrupt("tiff: deflate")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_zlib_stream() {
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(b"hello", 6);
        assert_eq!(decode(&compressed, 5).expect("decode"), b"hello");
    }

    #[test]
    fn truncated_stream_is_corrupt() {
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&[7u8; 64], 6);
        let half = &compressed[..compressed.len() / 2];
        assert!(matches!(
            decode(half, 64),
            Err(Error::Corrupt("tiff: deflate"))
        ));
    }

    #[test]
    fn caps_at_expected_and_ignores_excess() {
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&[3u8; 100], 6);
        let out = decode(&compressed, 10).expect("decode");
        assert_eq!(out.len(), 10);
    }
}
