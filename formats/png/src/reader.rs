use primateria_core::{Error, Result};

use crate::crc::crc32_parts;

/// One PNG chunk: a four-byte type and its payload (CRC already verified).
#[derive(Debug)]
pub(crate) struct Chunk<'a> {
    pub fourcc: [u8; 4],
    pub data: &'a [u8],
}

/// Walks `length | fourcc | payload | crc` records, verifying each CRC.
pub(crate) struct ChunkReader<'a> {
    rest: &'a [u8],
}

impl<'a> ChunkReader<'a> {
    pub(crate) fn new(input: &'a [u8]) -> Self {
        ChunkReader { rest: input }
    }
}

impl<'a> Iterator for ChunkReader<'a> {
    type Item = Result<Chunk<'a>>;

    /// `Corrupt("png: truncated chunk")` when a header, payload or CRC is missing;
    /// `Corrupt("png: crc mismatch")` when `crc32(fourcc ++ data)` disagrees.
    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() {
            return None;
        }
        if self.rest.len() < 12 {
            self.rest = &[];
            return Some(Err(Error::Corrupt("png: truncated chunk")));
        }
        let length =
            u32::from_be_bytes([self.rest[0], self.rest[1], self.rest[2], self.rest[3]]) as usize;
        let fourcc = [self.rest[4], self.rest[5], self.rest[6], self.rest[7]];
        let Some(payload_end) = 8usize.checked_add(length) else {
            self.rest = &[];
            return Some(Err(Error::Corrupt("png: truncated chunk")));
        };
        let Some(crc_end) = payload_end.checked_add(4) else {
            self.rest = &[];
            return Some(Err(Error::Corrupt("png: truncated chunk")));
        };
        if crc_end > self.rest.len() {
            self.rest = &[];
            return Some(Err(Error::Corrupt("png: truncated chunk")));
        }

        let data = &self.rest[8..payload_end];
        let stored = u32::from_be_bytes([
            self.rest[payload_end],
            self.rest[payload_end + 1],
            self.rest[payload_end + 2],
            self.rest[payload_end + 3],
        ]);

        self.rest = &self.rest[crc_end..];
        if crc32_parts(&fourcc, data) != stored {
            self.rest = &[];
            return Some(Err(Error::Corrupt("png: crc mismatch")));
        }
        Some(Ok(Chunk { fourcc, data }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::write_chunk;
    use primateria_core::Error;

    fn collect(chunks: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
        let mut out = Vec::new();
        for chunk in ChunkReader::new(chunks) {
            let chunk = chunk.unwrap();
            out.push((chunk.fourcc, chunk.data.to_vec()));
        }
        out
    }

    #[test]
    fn walks_chunks_in_order() {
        let mut bytes = Vec::new();
        write_chunk(&mut bytes, *b"IHDR", &[1, 2, 3]).unwrap();
        write_chunk(&mut bytes, *b"IDAT", &[4, 5]).unwrap();
        assert_eq!(
            collect(&bytes),
            vec![(*b"IHDR", vec![1, 2, 3]), (*b"IDAT", vec![4, 5]),]
        );
    }

    #[test]
    fn empty_input_has_no_chunks() {
        assert!(ChunkReader::new(&[]).next().is_none());
    }

    #[test]
    fn short_header_is_truncated() {
        let err = ChunkReader::new(&[0, 0, 0, 0, b'I'])
            .next()
            .unwrap()
            .unwrap_err();
        assert!(matches!(err, Error::Corrupt("png: truncated chunk")));
    }

    #[test]
    fn declared_length_past_end_is_truncated() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&100u32.to_be_bytes());
        bytes.extend_from_slice(b"tEXt");
        bytes.extend_from_slice(&[0; 4]);
        let err = ChunkReader::new(&bytes).next().unwrap().unwrap_err();
        assert!(matches!(err, Error::Corrupt("png: truncated chunk")));
    }

    #[test]
    fn bad_crc_is_rejected() {
        let mut bytes = Vec::new();
        write_chunk(&mut bytes, *b"tEXt", b"abc").unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        let err = ChunkReader::new(&bytes).next().unwrap().unwrap_err();
        assert!(matches!(err, Error::Corrupt("png: crc mismatch")));
    }
}
