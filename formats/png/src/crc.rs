/// CRC-32/IEEE (poly 0xEDB88320, init 0xFFFF_FFFF, final xor 0xFFFF_FFFF).
pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    crc32_update(CRC_INIT, bytes) ^ CRC_INIT
}

/// One raw CRC step over `bytes`, without the init/final xor. Eight bytes
/// at a time ("slicing by 8"), then one at a time.
pub(crate) fn crc32_update(crc: u32, bytes: &[u8]) -> u32 {
    let t = &CRC_TABLES;
    let mut crc = crc;
    let (blocks, rest) = bytes.as_chunks::<8>();
    for &[b0, b1, b2, b3, b4, b5, b6, b7] in blocks {
        let lo = crc ^ u32::from_le_bytes([b0, b1, b2, b3]);
        crc = t[7][(lo & 0xFF) as usize]
            ^ t[6][(lo >> 8 & 0xFF) as usize]
            ^ t[5][(lo >> 16 & 0xFF) as usize]
            ^ t[4][(lo >> 24) as usize]
            ^ t[3][usize::from(b4)]
            ^ t[2][usize::from(b5)]
            ^ t[1][usize::from(b6)]
            ^ t[0][usize::from(b7)];
    }
    for &byte in rest {
        crc = t[0][((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc
}

/// `crc32(first ++ second)` without concatenating the slices.
pub(crate) fn crc32_parts(first: &[u8], second: &[u8]) -> u32 {
    crc32_update(crc32_update(CRC_INIT, first), second) ^ CRC_INIT
}

const CRC_INIT: u32 = 0xFFFF_FFFF;

/// `[0]` is the byte-at-a-time table; `[k][i]` is the CRC of byte `i`
/// followed by `k` zero bytes.
const CRC_TABLES: [[u32; 256]; 8] = build_tables();

const fn build_tables() -> [[u32; 256]; 8] {
    let mut tables = [[0u32; 256]; 8];
    tables[0] = build_table();
    let mut i = 0;
    while i < 256 {
        let mut k = 1;
        while k < 8 {
            let prev = tables[k - 1][i];
            tables[k][i] = (prev >> 8) ^ tables[0][(prev & 0xFF) as usize];
            k += 1;
        }
        i += 1;
    }
    tables
}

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
    fn eight_at_a_time_matches_one_at_a_time() {
        let bytes: Vec<u8> = (0..1000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        for len in [0, 1, 7, 8, 9, 15, 16, 17, 999, 1000] {
            let mut slow = CRC_INIT;
            for &byte in &bytes[..len] {
                slow = CRC_TABLES[0][((slow ^ u32::from(byte)) & 0xFF) as usize] ^ (slow >> 8);
            }
            assert_eq!(crc32_update(CRC_INIT, &bytes[..len]), slow, "len {len}");
        }
    }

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
