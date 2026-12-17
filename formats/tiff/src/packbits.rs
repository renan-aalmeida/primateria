//! PackBits decode.

use primateria_core::{Error, Result};

/// `Corrupt("tiff: packbits run")` for a packet that runs past the end of the
/// input; the output is capped at `expected`.
pub(crate) fn decode(input: &[u8], expected: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < input.len() {
        let header = *input.get(pos).ok_or(Error::Corrupt("tiff: packbits run"))?;
        pos += 1;
        match header {
            0..=127 => {
                let count = usize::from(header) + 1;
                let end = pos
                    .checked_add(count)
                    .ok_or(Error::Corrupt("tiff: packbits run"))?;
                let literals = input
                    .get(pos..end)
                    .ok_or(Error::Corrupt("tiff: packbits run"))?;
                let take = count.min(expected.saturating_sub(out.len()));
                let literals = literals
                    .get(..take)
                    .ok_or(Error::Corrupt("tiff: packbits run"))?;
                out.extend_from_slice(literals);
                pos = end;
            }
            128 => {}
            _ => {
                let count = 257 - usize::from(header);
                let value = *input.get(pos).ok_or(Error::Corrupt("tiff: packbits run"))?;
                pos += 1;
                let take = count.min(expected.saturating_sub(out.len()));
                out.resize(out.len() + take, value);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_literal_run() {
        assert_eq!(decode(&[2, b'a', b'b', b'c'], 3).expect("decode"), b"abc");
    }

    #[test]
    fn decodes_replicate_runs() {
        assert_eq!(decode(&[255, 0x41], 2).expect("decode"), b"AA");
        let wide = decode(&[129, 0x42], 128).expect("decode");
        assert_eq!(wide, vec![b'B'; 128]);
    }

    #[test]
    fn skips_noop_128() {
        assert_eq!(decode(&[128, 0, b'x'], 1).expect("decode"), b"x");
    }

    #[test]
    fn truncated_packet_is_corrupt() {
        assert!(matches!(
            decode(&[2, b'a'], 4),
            Err(Error::Corrupt("tiff: packbits run"))
        ));
        assert!(matches!(
            decode(&[129], 4),
            Err(Error::Corrupt("tiff: packbits run"))
        ));
    }

    #[test]
    fn caps_output_at_expected() {
        let literal = decode(&[3, b'a', b'b', b'c', b'd'], 3).expect("decode");
        assert_eq!(literal, b"abc");
        let replicated = decode(&[129, 0x42], 10).expect("decode");
        assert_eq!(replicated.len(), 10);
    }
}
