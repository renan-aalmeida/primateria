use midas_core::{Error, Result};

pub(crate) const RIFF_HEADER_LEN: usize = 12;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Chunk<'a> {
    pub fourcc: [u8; 4],
    pub data: &'a [u8],
}

pub(crate) struct ChunkIter<'a> {
    rest: &'a [u8],
}

impl<'a> ChunkIter<'a> {
    pub(crate) fn new(body: &'a [u8]) -> Self {
        ChunkIter { rest: body }
    }
}

impl<'a> Iterator for ChunkIter<'a> {
    type Item = Result<Chunk<'a>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() {
            return None;
        }
        if self.rest.len() < 8 {
            self.rest = &[];
            return Some(Err(Error::Corrupt("webp: truncated chunk header")));
        }
        let fourcc = [self.rest[0], self.rest[1], self.rest[2], self.rest[3]];
        let len =
            u32::from_le_bytes([self.rest[4], self.rest[5], self.rest[6], self.rest[7]]) as usize;
        let body = &self.rest[8..];
        if body.len() < len {
            self.rest = &[];
            return Some(Err(Error::Corrupt("webp: truncated chunk")));
        }
        let data = &body[..len];
        // Chunk payloads are padded to an even length.
        let advance = 8 + len + (len & 1);
        self.rest = if self.rest.len() >= advance {
            &self.rest[advance..]
        } else {
            &[]
        };
        Some(Ok(Chunk { fourcc, data }))
    }
}

/// `Corrupt("webp: truncated riff header")` (< 12 bytes),
/// `Corrupt("webp: not a riff container")`, `Corrupt("webp: not a webp container")`,
/// `Corrupt("webp: truncated riff")` when `riff_size + 8 > input.len() || riff_size < 4`,
/// `Corrupt("webp: truncated chunk header")`, `Corrupt("webp: truncated chunk")`.
pub(crate) fn lossless_vp8l(input: &[u8]) -> Result<&[u8]> {
    if input.len() < RIFF_HEADER_LEN {
        return Err(Error::Corrupt("webp: truncated riff header"));
    }
    if &input[0..4] != b"RIFF" {
        return Err(Error::Corrupt("webp: not a riff container"));
    }
    if &input[8..12] != b"WEBP" {
        return Err(Error::Corrupt("webp: not a webp container"));
    }
    let riff_size = u32::from_le_bytes([input[4], input[5], input[6], input[7]]) as usize;
    // `saturating_add` keeps this sound on 32-bit targets (wasm32), where a hostile
    // `riff_size = 0xFFFF_FFFF` would otherwise overflow `usize`.
    let end = 8usize.saturating_add(riff_size);
    if riff_size < 4 || end > input.len() {
        return Err(Error::Corrupt("webp: truncated riff"));
    }
    let body = &input[RIFF_HEADER_LEN..end];
    for chunk in ChunkIter::new(body) {
        let chunk = chunk?;
        match &chunk.fourcc {
            b"VP8L" => return Ok(chunk.data),
            b"VP8 " => return Err(Error::UnsupportedFeature("webp: lossy VP8")),
            b"VP8X" => return Err(Error::UnsupportedFeature("webp: extended VP8X")),
            _ => {}
        }
    }
    Err(Error::UnsupportedFeature("webp: missing VP8L chunk"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn riff(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for (fourcc, data) in chunks {
            body.extend_from_slice(*fourcc);
            body.extend_from_slice(&(data.len() as u32).to_le_bytes());
            body.extend_from_slice(data);
            if data.len() % 2 == 1 {
                body.push(0);
            }
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
        out.extend_from_slice(b"WEBP");
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn walks_vp8l_chunk() {
        let file = riff(&[(b"VP8L", b"abc")]);
        assert_eq!(lossless_vp8l(&file).unwrap(), b"abc");
    }

    #[test]
    fn skips_metadata_chunks_before_vp8l() {
        let file = riff(&[(b"ICCP", b"profile"), (b"VP8L", b"payload")]);
        assert_eq!(lossless_vp8l(&file).unwrap(), b"payload");
    }

    #[test]
    fn lossy_vp8_is_unsupported() {
        let file = riff(&[(b"VP8 ", b"lossy")]);
        let err = lossless_vp8l(&file).unwrap_err();
        assert!(matches!(err, Error::UnsupportedFeature("webp: lossy VP8")));
    }

    #[test]
    fn vp8x_is_unsupported() {
        let file = riff(&[(b"VP8X", &[0u8; 10])]);
        let err = lossless_vp8l(&file).unwrap_err();
        assert!(matches!(
            err,
            Error::UnsupportedFeature("webp: extended VP8X")
        ));
    }

    #[test]
    fn truncated_chunk_is_corrupt() {
        let mut file = riff(&[(b"VP8L", b"abc")]);
        file[4] = 100; // back to a claim of a 100-byte container
        assert!(matches!(
            lossless_vp8l(&file).unwrap_err(),
            Error::Corrupt("webp: truncated riff")
        ));

        // A chunk whose declared length exceeds the body.
        let mut short = Vec::new();
        short.extend_from_slice(b"RIFF");
        short.extend_from_slice(&(12u32).to_le_bytes());
        short.extend_from_slice(b"WEBP");
        short.extend_from_slice(b"VP8L");
        short.extend_from_slice(&(10u32).to_le_bytes()); // claims 10, has 0
        assert!(matches!(
            lossless_vp8l(&short).unwrap_err(),
            Error::Corrupt("webp: truncated chunk")
        ));
    }

    #[test]
    fn huge_riff_size_is_rejected_without_overflow() {
        // A hostile RIFF size must not overflow usize on 32-bit targets (wasm32).
        let mut file = Vec::new();
        file.extend_from_slice(b"RIFF");
        file.extend_from_slice(&u32::MAX.to_le_bytes());
        file.extend_from_slice(b"WEBP");
        file.extend_from_slice(b"VP8L");
        file.extend_from_slice(&0u32.to_le_bytes());
        let err = lossless_vp8l(&file).unwrap_err();
        assert!(matches!(err, Error::Corrupt("webp: truncated riff")));
    }

    #[test]
    fn odd_chunk_payload_is_padded() {
        let file = riff(&[(b"ICCP", b"abc"), (b"VP8L", b"xyz")]);
        assert_eq!(lossless_vp8l(&file).unwrap(), b"xyz");
    }

    #[test]
    fn not_a_webp_container() {
        let mut wave = Vec::new();
        wave.extend_from_slice(b"RIFF");
        wave.extend_from_slice(&(4u32).to_le_bytes());
        wave.extend_from_slice(b"WAVE");
        assert!(matches!(
            lossless_vp8l(&wave).unwrap_err(),
            Error::Corrupt("webp: not a webp container")
        ));

        let err = lossless_vp8l(&[0u8; 11]).unwrap_err();
        assert!(matches!(err, Error::Corrupt("webp: truncated riff header")));
    }

    #[test]
    fn missing_vp8l_is_unsupported() {
        let file = riff(&[(b"ICCP", b"profile")]);
        let err = lossless_vp8l(&file).unwrap_err();
        assert!(matches!(
            err,
            Error::UnsupportedFeature("webp: missing VP8L chunk")
        ));
    }

    #[test]
    fn truncated_chunk_header_is_corrupt() {
        let mut file = Vec::new();
        file.extend_from_slice(b"RIFF");
        file.extend_from_slice(&(8u32).to_le_bytes());
        file.extend_from_slice(b"WEBP");
        file.extend_from_slice(b"VP8"); // 3 of the 4 fourcc bytes
        file.push(0);
        let err = lossless_vp8l(&file).unwrap_err();
        assert!(matches!(
            err,
            Error::Corrupt("webp: truncated chunk header")
        ));
    }
}
