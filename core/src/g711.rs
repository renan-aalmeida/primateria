//! G.711 companded samples (A-law and μ-law), as WAV, AIFF-C and Sun AU
//! store telephone audio: one byte per sample, expanded to 16-bit PCM with
//! the ITU-T G.711 tables, the values `ffmpeg` decodes to.

/// One A-law byte as 16-bit PCM (13 significant bits, left-justified).
pub fn alaw_to_i16(byte: u8) -> i16 {
    let a = byte ^ 0x55;
    let segment = (a & 0x70) >> 4;
    let mut value = i32::from(a & 0x0F) << 4;
    value += if segment == 0 { 8 } else { 0x108 };
    if segment > 1 {
        value <<= segment - 1;
    }
    (if a & 0x80 != 0 { value } else { -value }) as i16
}

/// One μ-law byte as 16-bit PCM (14 significant bits, left-justified).
pub fn mulaw_to_i16(byte: u8) -> i16 {
    let u = !byte;
    let value = ((i32::from(u & 0x0F) << 3) + 0x84) << ((u & 0x70) >> 4);
    (if u & 0x80 != 0 {
        0x84 - value
    } else {
        value - 0x84
    }) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alaw_matches_the_g711_table() {
        // Silence codes, both signs of the smallest and largest steps.
        assert_eq!(alaw_to_i16(0xD5), 8);
        assert_eq!(alaw_to_i16(0x55), -8);
        assert_eq!(alaw_to_i16(0xAA), 32256);
        assert_eq!(alaw_to_i16(0x2A), -32256);
        assert_eq!(alaw_to_i16(0xD4), 24);
    }

    #[test]
    fn mulaw_matches_the_g711_table() {
        assert_eq!(mulaw_to_i16(0xFF), 0);
        assert_eq!(mulaw_to_i16(0x7F), 0);
        assert_eq!(mulaw_to_i16(0x80), 32124);
        assert_eq!(mulaw_to_i16(0x00), -32124);
        assert_eq!(mulaw_to_i16(0xFE), 8);
    }

    #[test]
    fn both_laws_are_odd_symmetric() {
        for byte in 0..=0x7Fu8 {
            assert_eq!(alaw_to_i16(byte), -alaw_to_i16(byte | 0x80));
            assert_eq!(mulaw_to_i16(byte), -mulaw_to_i16(byte | 0x80));
        }
    }
}
