use primateria_core::{Confidence, Probe};

use crate::header::{has_footer, parse};

#[derive(Debug, Default, Clone, Copy)]
pub struct TgaProbe;

impl Probe for TgaProbe {
    /// TGA has no magic number. `Weak` when the header is one the decoder
    /// accepts and the input holds the image ID and colour map (plus every
    /// pixel byte for uncompressed types); `Certain` when the TGA 2.0 footer
    /// also ends the input; `No` otherwise.
    fn probe(&self, input: &[u8]) -> Confidence {
        let Ok(header) = parse(input) else {
            return Confidence::No;
        };
        let pixel_bytes = if header.rle {
            0
        } else {
            u64::from(header.width) * u64::from(header.height) * header.bytes_per_pixel() as u64
        };
        if header.data_offset as u64 + pixel_bytes > input.len() as u64 {
            Confidence::No
        } else if has_footer(input) {
            Confidence::Certain
        } else {
            Confidence::Weak
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::header::SIGNATURE;

    /// 2x2 24-bit truecolour with all 12 pixel bytes.
    fn tga() -> Vec<u8> {
        let mut file = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 2, 0, 24, 0x20];
        file.extend_from_slice(&[0x55; 12]);
        file
    }

    fn with_footer(mut file: Vec<u8>) -> Vec<u8> {
        file.extend_from_slice(&[0; 8]);
        file.extend_from_slice(SIGNATURE);
        file
    }

    fn with(at: usize, value: u8) -> Vec<u8> {
        let mut file = tga();
        file[at] = value;
        file
    }

    #[test]
    fn sane_header_is_weak_and_footer_makes_it_certain() {
        assert_eq!(TgaProbe.probe(&tga()), Confidence::Weak);
        assert_eq!(TgaProbe.probe(&with_footer(tga())), Confidence::Certain);
    }

    #[test]
    fn footer_does_not_rescue_a_bad_header() {
        assert_eq!(TgaProbe.probe(&with_footer(with(2, 4))), Confidence::No);
    }

    #[test]
    fn every_weak_condition_is_required() {
        for (at, value, why) in [
            (1, 2, "colour map type 2"),
            (1, 1, "map present with entry size 0"),
            (2, 1, "colour-mapped without a map"),
            (2, 0, "no image data"),
            (2, 32, "Huffman image type"),
            (16, 8, "8-bit truecolour"),
            (12, 0, "zero width"),
            (14, 0, "zero height"),
            (17, 0x60, "descriptor bit 6"),
            (17, 0xA0, "descriptor bit 7"),
        ] {
            assert_eq!(TgaProbe.probe(&with(at, value)), Confidence::No, "{why}");
        }
    }

    #[test]
    fn uncompressed_pixels_must_be_present() {
        let mut file = tga();
        file.pop();
        assert_eq!(TgaProbe.probe(&file), Confidence::No);
        // RLE only needs the header, image ID and colour map.
        let mut rle = tga();
        rle[2] = 10;
        rle.truncate(18);
        assert_eq!(TgaProbe.probe(&rle), Confidence::Weak);
        rle[0] = 1; // a one-byte image ID that is missing
        assert_eq!(TgaProbe.probe(&rle), Confidence::No);
    }

    #[test]
    fn image_id_and_colour_map_count_towards_the_size() {
        // 1-byte ID, 2 entries of 24 bits, then 4 index bytes.
        let mut file = vec![1, 1, 1, 0, 0, 2, 0, 24, 0, 0, 0, 0, 2, 0, 2, 0, 8, 0];
        file.extend_from_slice(&[0; 1 + 6 + 4]);
        assert_eq!(TgaProbe.probe(&file), Confidence::Weak);
        file.pop();
        assert_eq!(TgaProbe.probe(&file), Confidence::No);
    }

    #[test]
    fn short_input_is_no() {
        assert_eq!(TgaProbe.probe(&[]), Confidence::No);
        assert_eq!(TgaProbe.probe(&tga()[..17]), Confidence::No);
    }

    #[test]
    fn other_signatures_are_no() {
        for bytes in [
            &b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0"[..],
            b"\xFF\xD8\xFF\xE0\0\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0",
            b"BM\x46\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\x01\0",
            b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff\0",
            b"RIFF\x24\0\0\0WEBPVP8L\x18\0\0\0\x2f\0",
            b"II*\0\x08\0\0\0\x0b\0\0\x01\x03\0\x01\0\0\0\x01\0",
            b"qoif\0\0\0\x01\0\0\0\x01\x04\x00\0\0\0\0\0\0",
        ] {
            assert_eq!(TgaProbe.probe(bytes), Confidence::No, "{bytes:?}");
        }
    }

    #[test]
    fn random_bytes_are_no() {
        let mut state = 0x9E37_79B9u32;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        for _ in 0..10_000 {
            let length = (next() % 300) as usize;
            let bytes: Vec<u8> = (0..length).map(|_| next() as u8).collect();
            assert_eq!(TgaProbe.probe(&bytes), Confidence::No, "{bytes:?}");
        }
    }
}
