//! The 18-byte header, the TGA 2.0 footer and the extension area's attribute
//! type. `parse` is shared by the probe and the decoder, so both agree on what
//! a sane header is.

use primateria_core::{Error, Result};

pub(crate) const HEADER_LEN: usize = 18;
/// Extension and developer area offsets (8 bytes), then the signature.
pub(crate) const FOOTER_LEN: usize = 26;
pub(crate) const SIGNATURE: &[u8; 18] = b"TRUEVISION-XFILE.\0";
/// Fixed-length part of a TGA 2.0 extension area.
const EXTENSION_LEN: usize = 495;
/// Offset of the Attributes Type byte inside the extension area.
const ATTRIBUTES_TYPE: usize = 494;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    ColorMapped,
    TrueColor,
    Gray,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Header {
    pub kind: Kind,
    pub rle: bool,
    pub width: u32,
    pub height: u32,
    pub pixel_depth: u8,
    /// Descriptor bits 0-3.
    pub alpha_bits: u8,
    /// Descriptor bit 4.
    pub right_to_left: bool,
    /// Descriptor bit 5.
    pub top_down: bool,
    pub map_first: u16,
    /// 0 when the colour map type is 0.
    pub map_entry_bits: u8,
    /// Colour map start: header + image ID.
    pub map_offset: usize,
    /// Pixel data start: header + image ID + colour map.
    pub data_offset: usize,
}

impl Header {
    pub(crate) fn bytes_per_pixel(&self) -> usize {
        usize::from(self.pixel_depth).div_ceil(8)
    }

    pub(crate) fn map_entry_bytes(&self) -> usize {
        usize::from(self.map_entry_bits).div_ceil(8)
    }
}

/// Validates the 18-byte header. Errors:
/// `Corrupt("tga: truncated header")`, `Corrupt("tga: invalid image type")`,
/// `Corrupt("tga: invalid colour map type")`,
/// `UnsupportedFeature("tga: 16-bit colour map index")`,
/// `Corrupt("tga: invalid pixel depth")`,
/// `Corrupt("tga: invalid colour map entry size")`, `Corrupt("dimensions: zero")`,
/// `Corrupt("tga: reserved descriptor bits")`.
pub(crate) fn parse(input: &[u8]) -> Result<Header> {
    let h: &[u8; HEADER_LEN] = input
        .first_chunk()
        .ok_or(Error::Corrupt("tga: truncated header"))?;
    let le16 = |at: usize| u16::from_le_bytes([h[at], h[at + 1]]);
    let (id_len, map_type, image_type, depth, descriptor) = (h[0], h[1], h[2], h[16], h[17]);

    let (kind, rle) = match image_type {
        1 => (Kind::ColorMapped, false),
        2 => (Kind::TrueColor, false),
        3 => (Kind::Gray, false),
        9 => (Kind::ColorMapped, true),
        10 => (Kind::TrueColor, true),
        11 => (Kind::Gray, true),
        _ => return Err(Error::Corrupt("tga: invalid image type")),
    };
    // Colour-mapped images need a map; the others may carry one, unused.
    if !(map_type == 1 || map_type == 0 && kind != Kind::ColorMapped) {
        return Err(Error::Corrupt("tga: invalid colour map type"));
    }
    let depth_ok = match kind {
        Kind::ColorMapped if depth == 16 => {
            return Err(Error::UnsupportedFeature("tga: 16-bit colour map index"))
        }
        Kind::ColorMapped => depth == 8,
        Kind::TrueColor => matches!(depth, 15 | 16 | 24 | 32),
        Kind::Gray => matches!(depth, 8 | 16),
    };
    if !depth_ok {
        return Err(Error::Corrupt("tga: invalid pixel depth"));
    }
    let (map_len, map_entry_bits) = if map_type == 1 {
        if !matches!(h[7], 15 | 16 | 24 | 32) {
            return Err(Error::Corrupt("tga: invalid colour map entry size"));
        }
        (usize::from(le16(5)), h[7])
    } else {
        (0, 0)
    };
    let (width, height) = (u32::from(le16(12)), u32::from(le16(14)));
    if width == 0 || height == 0 {
        return Err(Error::Corrupt("dimensions: zero"));
    }
    if descriptor & 0xC0 != 0 {
        return Err(Error::Corrupt("tga: reserved descriptor bits"));
    }

    let map_offset = HEADER_LEN + usize::from(id_len);
    Ok(Header {
        kind,
        rle,
        width,
        height,
        pixel_depth: depth,
        alpha_bits: descriptor & 0x0F,
        right_to_left: descriptor & 0x10 != 0,
        top_down: descriptor & 0x20 != 0,
        map_first: le16(3),
        map_entry_bits,
        map_offset,
        data_offset: map_offset + map_len * usize::from(map_entry_bits).div_ceil(8),
    })
}

/// True when the input ends with a TGA 2.0 footer.
pub(crate) fn has_footer(input: &[u8]) -> bool {
    input.len() >= HEADER_LEN + FOOTER_LEN && input.ends_with(SIGNATURE)
}

/// The extension area's Attributes Type, when the footer points at a whole
/// extension area between the header and the footer; otherwise `None`.
pub(crate) fn attributes_type(input: &[u8]) -> Option<u8> {
    if !has_footer(input) {
        return None;
    }
    let footer = input.len() - FOOTER_LEN;
    let offset = u32::from_le_bytes(*input[footer..].first_chunk()?);
    let offset = usize::try_from(offset)
        .ok()
        .filter(|&at| at >= HEADER_LEN)?;
    let area = input[..footer].get(offset..)?.get(..EXTENSION_LEN)?;
    let size = u16::from_le_bytes([area[0], area[1]]);
    (usize::from(size) >= EXTENSION_LEN).then_some(area[ATTRIBUTES_TYPE])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 24-bit truecolour, 2x1, top-left.
    fn header() -> [u8; HEADER_LEN] {
        [0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 1, 0, 24, 0x20]
    }

    fn with(at: usize, value: u8) -> [u8; HEADER_LEN] {
        let mut h = header();
        h[at] = value;
        h
    }

    fn error(bytes: &[u8]) -> Error {
        parse(bytes).expect_err("header must fail")
    }

    #[test]
    fn reads_every_field() {
        let mut h = header();
        h[0] = 3; // ID length
        h[1] = 1; // unused colour map on a truecolour image
        h[3..5].copy_from_slice(&7u16.to_le_bytes());
        h[5..7].copy_from_slice(&4u16.to_le_bytes());
        h[7] = 16;
        h[17] = 0x38; // top-left, right-to-left, 8 alpha bits
        let header = parse(&h).unwrap();
        assert_eq!(header.kind, Kind::TrueColor);
        assert!(!header.rle);
        assert_eq!((header.width, header.height), (2, 1));
        assert_eq!(header.alpha_bits, 8);
        assert!(header.right_to_left && header.top_down);
        assert_eq!(header.map_first, 7);
        assert_eq!(header.map_offset, 21);
        assert_eq!(header.data_offset, 21 + 4 * 2);
    }

    #[test]
    fn maps_image_types() {
        for (image_type, map_type, depth, kind, rle) in [
            (1, 1, 8, Kind::ColorMapped, false),
            (2, 0, 24, Kind::TrueColor, false),
            (3, 0, 8, Kind::Gray, false),
            (9, 1, 8, Kind::ColorMapped, true),
            (10, 0, 24, Kind::TrueColor, true),
            (11, 0, 8, Kind::Gray, true),
        ] {
            let mut h = with(2, image_type);
            h[1] = map_type;
            h[7] = 24;
            h[16] = depth;
            let header = parse(&h).unwrap();
            assert_eq!((header.kind, header.rle), (kind, rle), "type {image_type}");
        }
    }

    #[test]
    fn rejects_other_image_types() {
        for image_type in [0, 4, 8, 12, 32, 33, 255] {
            assert!(matches!(
                error(&with(2, image_type)),
                Error::Corrupt("tga: invalid image type")
            ));
        }
    }

    #[test]
    fn colour_map_type_must_match_the_image_type() {
        for map_type in [2, 255] {
            assert!(matches!(
                error(&with(1, map_type)),
                Error::Corrupt("tga: invalid colour map type")
            ));
        }
        let mut h = with(2, 1);
        h[16] = 8;
        assert!(matches!(
            error(&h),
            Error::Corrupt("tga: invalid colour map type")
        ));
    }

    #[test]
    fn pixel_depth_must_fit_the_image_type() {
        for (image_type, map_type, bad) in [
            (1, 1, [1, 15, 24, 32]),
            (2, 0, [8, 1, 31, 33]),
            (3, 0, [1, 15, 24, 32]),
        ] {
            for depth in bad {
                let mut h = with(2, image_type);
                h[1] = map_type;
                h[7] = 24;
                h[16] = depth;
                assert!(
                    matches!(error(&h), Error::Corrupt("tga: invalid pixel depth")),
                    "type {image_type} depth {depth}"
                );
            }
        }
    }

    #[test]
    fn sixteen_bit_colour_map_indices_are_unsupported() {
        let mut h = with(2, 1);
        h[1] = 1;
        h[7] = 24;
        h[16] = 16;
        assert!(matches!(
            error(&h),
            Error::UnsupportedFeature("tga: 16-bit colour map index")
        ));
    }

    #[test]
    fn colour_map_entry_size_is_checked_when_present() {
        for bits in [0, 8, 17, 33] {
            let mut h = with(1, 1);
            h[7] = bits;
            assert!(matches!(
                error(&h),
                Error::Corrupt("tga: invalid colour map entry size")
            ));
        }
        // Without a map the field is ignored.
        assert!(parse(&with(7, 99)).is_ok());
    }

    #[test]
    fn rejects_zero_dimensions_and_reserved_bits() {
        assert!(matches!(
            error(&with(12, 0)),
            Error::Corrupt("dimensions: zero")
        ));
        assert!(matches!(
            error(&with(14, 0)),
            Error::Corrupt("dimensions: zero")
        ));
        for descriptor in [0x40, 0x80, 0xE0] {
            assert!(matches!(
                error(&with(17, descriptor)),
                Error::Corrupt("tga: reserved descriptor bits")
            ));
        }
    }

    #[test]
    fn short_input_is_a_truncated_header() {
        assert!(matches!(
            error(&header()[..17]),
            Error::Corrupt("tga: truncated header")
        ));
    }

    fn with_extension(attributes: u8, size: u16, offset: u32) -> Vec<u8> {
        let mut file = header().to_vec();
        file.extend_from_slice(&[0; 6]);
        let mut area = vec![0u8; EXTENSION_LEN];
        area[..2].copy_from_slice(&size.to_le_bytes());
        area[ATTRIBUTES_TYPE] = attributes;
        file.extend_from_slice(&area);
        file.extend_from_slice(&offset.to_le_bytes());
        file.extend_from_slice(&[0; 4]);
        file.extend_from_slice(SIGNATURE);
        file
    }

    #[test]
    fn reads_the_attributes_type_through_the_footer() {
        assert!(has_footer(&with_extension(3, 495, 24)));
        assert_eq!(attributes_type(&with_extension(3, 495, 24)), Some(3));
        assert_eq!(attributes_type(&with_extension(0, 495, 24)), Some(0));
    }

    #[test]
    fn ignores_a_missing_short_or_misplaced_extension_area() {
        assert_eq!(attributes_type(&with_extension(3, 495, 0)), None);
        assert_eq!(attributes_type(&with_extension(3, 494, 24)), None);
        // Points past the footer start: the area would overlap the footer.
        assert_eq!(attributes_type(&with_extension(3, 495, 25)), None);
        assert_eq!(attributes_type(&with_extension(3, 495, u32::MAX)), None);
        let mut no_footer = with_extension(3, 495, 24);
        no_footer.pop();
        assert!(!has_footer(&no_footer));
        assert_eq!(attributes_type(&no_footer), None);
    }
}
