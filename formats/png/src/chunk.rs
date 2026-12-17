use primateria_core::{Error, Result};

use crate::crc::crc32;

/// Appends `length (u32 BE) | fourcc | data | crc32(fourcc ++ data) (u32 BE)`.
/// `LimitExceeded("png: chunk too large")` if `data.len() > u32::MAX`.
pub(crate) fn write_chunk(out: &mut Vec<u8>, fourcc: [u8; 4], data: &[u8]) -> Result<()> {
    let length =
        u32::try_from(data.len()).map_err(|_| Error::LimitExceeded("png: chunk too large"))?;
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(&fourcc);
    out.extend_from_slice(data);

    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(&fourcc);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iend_chunk_bytes() {
        let mut out = Vec::new();
        write_chunk(&mut out, *b"IEND", &[]).unwrap();
        assert_eq!(
            out,
            [0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]
        );
    }

    #[test]
    fn crc_covers_type_and_data() {
        let mut out = Vec::new();
        write_chunk(&mut out, *b"tEXt", b"a").unwrap();
        assert_eq!(&out[..4], &1u32.to_be_bytes());
        assert_eq!(&out[out.len() - 4..], &crc32(b"tEXta").to_be_bytes());
    }
}
