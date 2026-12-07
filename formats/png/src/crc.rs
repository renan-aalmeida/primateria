/// CRC-32/IEEE (poly 0xEDB88320, init 0xFFFF_FFFF, final xor 0xFFFF_FFFF).
pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    crc32_update(CRC_INIT, bytes) ^ CRC_INIT
}

/// One raw CRC step over `bytes`, without the init/final xor.
pub(crate) fn crc32_update(crc: u32, bytes: &[u8]) -> u32 {
    let mut crc = crc;
    for &byte in bytes {
        let index = ((crc ^ u32::from(byte)) & 0xFF) as usize;
        crc = CRC_TABLE[index] ^ (crc >> 8);
    }
    crc
}

/// `crc32(first ++ second)` without concatenating the slices.
pub(crate) fn crc32_parts(first: &[u8], second: &[u8]) -> u32 {
    crc32_update(crc32_update(CRC_INIT, first), second) ^ CRC_INIT
}

const CRC_INIT: u32 = 0xFFFF_FFFF;

const CRC_TABLE: [u32; 256] = build_table();

const fn build_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                0xEDB8_8320 ^ (crc >> 1)
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_empty_is_zero() {
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn crc32_iend_is_known_value() {
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
    }

    #[test]
    fn crc32_check_string_is_known_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn crc32_parts_matches_concatenation() {
        let mut joined = Vec::new();
        joined.extend_from_slice(b"tEXt");
        joined.extend_from_slice(b"abc");
        assert_eq!(crc32_parts(b"tEXt", b"abc"), crc32(&joined));
        assert_eq!(crc32_parts(b"IEND", b""), crc32(b"IEND"));
    }
}
