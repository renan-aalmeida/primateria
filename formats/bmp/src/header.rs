//! File header and DIB header parsing, including where the palette starts.

use primateria_core::{Error, Result};

/// Length of `BITMAPFILEHEADER`; the DIB header follows immediately.
pub(crate) const FILE_HEADER_LEN: usize = 14;

/// File offset of the 12-byte colour-mask block after a 40-byte
/// `BI_BITFIELDS` header.
const INFO_MASK_BLOCK_END: usize = 66;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeaderKind {
    Core,
    Info,
    V2,
    V3,
    V4,
    V5,
}

impl HeaderKind {
    /// 12/40/52/56/108/124 → `Ok`; 64 → `UnsupportedFeature("bmp: OS/2 v2 header")`;
    /// anything else → `Corrupt("bmp: invalid header size")`.
    pub(crate) fn from_size(size: u32) -> Result<Self> {
        match size {
            12 => Ok(HeaderKind::Core),
            40 => Ok(HeaderKind::Info),
            52 => Ok(HeaderKind::V2),
            56 => Ok(HeaderKind::V3),
            108 => Ok(HeaderKind::V4),
            124 => Ok(HeaderKind::V5),
            64 => Err(Error::UnsupportedFeature("bmp: OS/2 v2 header")),
            _ => Err(Error::Corrupt("bmp: invalid header size")),
        }
    }

    /// `Core` → 3, otherwise 4.
    pub(crate) fn palette_entry_size(self) -> usize {
        match self {
            HeaderKind::Core => 3,
            _ => 4,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FileHeader {
    pub pixels_offset: u32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RawMasks {
    pub red: u32,
    pub green: u32,
    pub blue: u32,
    pub alpha: u32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct InfoHeader {
    pub kind: HeaderKind,
    pub width: u32,
    pub height: u32,
    pub top_down: bool,
    pub bit_count: u16,
    pub compression: u32,
    pub colors_used: u32,
    pub masks: Option<RawMasks>,
    pub header_end: usize,
    pub palette_offset: usize,
    /// `biXPelsPerMeter` and `biYPelsPerMeter` as dots per inch; none when
    /// either is 0 or negative, or the header is too short to hold them.
    pub dpi: Option<(f32, f32)>,
}

/// `Corrupt("bmp: bad signature")` for `input.len() < 2 || input[..2] != b"BM"`;
/// `Corrupt("bmp: truncated data")` for a file shorter than 14 bytes.
pub(crate) fn parse_file_header(input: &[u8]) -> Result<FileHeader> {
    if input.len() < 2 || &input[..2] != b"BM" {
        return Err(Error::Corrupt("bmp: bad signature"));
    }
    if input.len() < FILE_HEADER_LEN {
        return Err(Error::Corrupt("bmp: truncated data"));
    }
    Ok(FileHeader {
        pixels_offset: le32(input, 10),
    })
}

/// Parses the DIB header, validating size, geometry, compression and the
/// location of the colour masks.
///
/// `Corrupt("bmp: truncated data")` when `14 + biSize` is not in `input`.
pub(crate) fn parse_info_header(input: &[u8]) -> Result<InfoHeader> {
    let size_bytes = input
        .get(FILE_HEADER_LEN..FILE_HEADER_LEN + 4)
        .ok_or(Error::Corrupt("bmp: truncated data"))?;
    let bi_size = u32::from_le_bytes([size_bytes[0], size_bytes[1], size_bytes[2], size_bytes[3]]);
    let header_end = FILE_HEADER_LEN
        .checked_add(bi_size as usize)
        .ok_or(Error::Corrupt("bmp: truncated data"))?;
    if header_end > input.len() {
        return Err(Error::Corrupt("bmp: truncated data"));
    }
    let kind = HeaderKind::from_size(bi_size)?;

    if kind == HeaderKind::Core {
        let width = u32::from(le16(input, 18));
        let height = u32::from(le16(input, 20));
        let planes = le16(input, 22);
        let bit_count = le16(input, 24);
        if planes != 1 {
            return Err(Error::Corrupt("bmp: invalid planes"));
        }
        if !matches!(bit_count, 1 | 4 | 8 | 24) {
            return Err(Error::Corrupt("bmp: invalid bit depth"));
        }
        return Ok(InfoHeader {
            kind,
            width,
            height,
            top_down: false,
            bit_count,
            compression: 0,
            colors_used: 0,
            masks: None,
            header_end,
            palette_offset: header_end,
            dpi: None,
        });
    }

    let width_raw = le_i32(input, 18);
    let height_raw = le_i32(input, 22);
    let planes = le16(input, 26);
    let bit_count = le16(input, 28);
    let compression = le32(input, 30);
    let colors_used = le32(input, 46);

    if planes != 1 {
        return Err(Error::Corrupt("bmp: invalid planes"));
    }
    // BI_JPEG and BI_PNG may leave the depth (0) to the embedded image.
    let embedded = matches!(compression, 4 | 5);
    let valid_depth = matches!(bit_count, 1 | 4 | 8 | 16 | 24 | 32) || (embedded && bit_count == 0);
    if !valid_depth {
        return Err(Error::Corrupt("bmp: invalid bit depth"));
    }
    if width_raw < 0 {
        return Err(Error::Corrupt("bmp: negative width"));
    }
    let (height, top_down) = if height_raw == i32::MIN {
        return Err(Error::Corrupt("bmp: invalid height"));
    } else if height_raw < 0 {
        (height_raw.unsigned_abs(), true)
    } else {
        (height_raw as u32, false)
    };

    match compression {
        0 => {}
        1 if bit_count == 8 && !top_down => {}
        2 if bit_count == 4 && !top_down => {}
        3 if matches!(bit_count, 16 | 32) => {}
        1..=3 => return Err(Error::Corrupt("bmp: invalid compression")),
        4 | 5 => {}
        6 => return Err(Error::UnsupportedFeature("bmp: BI_ALPHABITFIELDS")),
        11..=13 => return Err(Error::UnsupportedFeature("bmp: CMYK")),
        _ => return Err(Error::Corrupt("bmp: invalid compression")),
    }

    let (masks, palette_offset) = if compression == 3 {
        match kind {
            HeaderKind::Info => {
                if input.len() < INFO_MASK_BLOCK_END {
                    return Err(Error::Corrupt("bmp: truncated data"));
                }
                let masks = RawMasks {
                    red: le32(input, 54),
                    green: le32(input, 58),
                    blue: le32(input, 62),
                    alpha: 0,
                };
                (Some(masks), INFO_MASK_BLOCK_END)
            }
            _ => {
                let alpha = if bi_size >= 56 { le32(input, 66) } else { 0 };
                let masks = RawMasks {
                    red: le32(input, 54),
                    green: le32(input, 58),
                    blue: le32(input, 62),
                    alpha,
                };
                (Some(masks), header_end)
            }
        }
    } else {
        (None, header_end)
    };

    Ok(InfoHeader {
        kind,
        width: width_raw as u32,
        height,
        top_down,
        bit_count,
        compression,
        colors_used,
        masks,
        header_end,
        palette_offset,
        dpi: (header_end >= 46)
            .then(|| (le_i32(input, 38), le_i32(input, 42)))
            .filter(|&(x, y)| x > 0 && y > 0)
            .map(|(x, y)| (x as f32 * 0.0254, y as f32 * 0.0254)),
    })
}

fn le16(input: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([input[offset], input[offset + 1]])
}

fn le32(input: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        input[offset],
        input[offset + 1],
        input[offset + 2],
        input[offset + 3],
    ])
}

fn le_i32(input: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes([
        input[offset],
        input[offset + 1],
        input[offset + 2],
        input[offset + 3],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&((FILE_HEADER_LEN + bytes.len()) as u32).to_le_bytes());
        out.extend_from_slice(bytes);
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn dib(
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bpp: u16,
        compression: u32,
        colors_used: u32,
    ) -> Vec<u8> {
        let mut out = vec![0u8; size as usize];
        out[0..4].copy_from_slice(&size.to_le_bytes());
        if size == 12 {
            out[4..6].copy_from_slice(&(width as u16).to_le_bytes());
            out[6..8].copy_from_slice(&(height as u16).to_le_bytes());
            out[8..10].copy_from_slice(&planes.to_le_bytes());
            out[10..12].copy_from_slice(&bpp.to_le_bytes());
        } else if size >= 40 {
            out[4..8].copy_from_slice(&width.to_le_bytes());
            out[8..12].copy_from_slice(&height.to_le_bytes());
            out[12..14].copy_from_slice(&planes.to_le_bytes());
            out[14..16].copy_from_slice(&bpp.to_le_bytes());
            out[16..20].copy_from_slice(&compression.to_le_bytes());
            out[32..36].copy_from_slice(&colors_used.to_le_bytes());
        }
        out
    }

    fn parse(bytes: &[u8]) -> InfoHeader {
        parse_info_header(&file(bytes)).expect("header parses")
    }

    fn header_error(bytes: &[u8]) -> Error {
        parse_info_header(&file(bytes)).expect_err("header must fail")
    }

    #[test]
    fn accepts_all_six_header_sizes() {
        for (size, kind, end) in [
            (12u32, HeaderKind::Core, 26usize),
            (40, HeaderKind::Info, 54),
            (52, HeaderKind::V2, 66),
            (56, HeaderKind::V3, 70),
            (108, HeaderKind::V4, 122),
            (124, HeaderKind::V5, 138),
        ] {
            let info = parse(&dib(size, 3, 2, 1, 24, 0, 0));
            assert_eq!(info.kind, kind, "size {size}");
            assert_eq!(info.header_end, end, "size {size}");
            assert_eq!(info.palette_offset, end, "size {size}");
            assert_eq!((info.width, info.height), (3, 2), "size {size}");
        }
    }

    #[test]
    fn rejects_unknown_header_sizes() {
        for size in [13u32, 20, 39, 41] {
            assert!(
                matches!(
                    header_error(&dib(size, 3, 2, 1, 24, 0, 0)),
                    Error::Corrupt("bmp: invalid header size")
                ),
                "size {size}"
            );
        }
    }

    #[test]
    fn rejects_os2_v2_header() {
        assert!(matches!(
            header_error(&dib(64, 3, 2, 1, 24, 0, 0)),
            Error::UnsupportedFeature("bmp: OS/2 v2 header")
        ));
    }

    #[test]
    fn truncated_header_is_corrupt() {
        let mut bytes = dib(108, 3, 2, 1, 24, 0, 0);
        bytes.truncate(46);
        assert!(matches!(
            header_error(&bytes),
            Error::Corrupt("bmp: truncated data")
        ));
    }

    #[test]
    fn truncated_file_header_is_corrupt() {
        let mut bytes = b"BM".to_vec();
        bytes.extend_from_slice(&[0u8; 11]);
        assert!(matches!(
            parse_file_header(&bytes),
            Err(Error::Corrupt("bmp: truncated data"))
        ));
    }

    #[test]
    fn rejects_bad_signature() {
        let mut bytes = b"XX".to_vec();
        bytes.extend_from_slice(&[0u8; 12]);
        assert!(matches!(
            parse_file_header(&bytes),
            Err(Error::Corrupt("bmp: bad signature"))
        ));
    }

    #[test]
    fn core_header_reads_u16_fields() {
        let info = parse(&dib(12, 3, 2, 1, 8, 0, 0));
        assert_eq!(info.kind, HeaderKind::Core);
        assert_eq!((info.width, info.height), (3, 2));
        assert_eq!(info.bit_count, 8);
        assert_eq!(info.compression, 0);
        assert!(!info.top_down);
        assert_eq!(info.header_end, 26);
        assert_eq!(info.palette_offset, 26);
    }

    #[test]
    fn core_header_rejects_16bpp() {
        assert!(matches!(
            header_error(&dib(12, 3, 2, 1, 16, 0, 0)),
            Error::Corrupt("bmp: invalid bit depth")
        ));
    }

    #[test]
    fn rejects_negative_width() {
        assert!(matches!(
            header_error(&dib(40, -1, 2, 1, 24, 0, 0)),
            Error::Corrupt("bmp: negative width")
        ));
    }

    #[test]
    fn rejects_i32_min_height() {
        assert!(matches!(
            header_error(&dib(40, 3, i32::MIN, 1, 24, 0, 0)),
            Error::Corrupt("bmp: invalid height")
        ));
    }

    #[test]
    fn accepts_top_down_height() {
        let info = parse(&dib(40, 3, -2, 1, 24, 0, 0));
        assert!(info.top_down);
        assert_eq!(info.height, 2);
    }

    #[test]
    fn rejects_bad_plane_count() {
        assert!(matches!(
            header_error(&dib(40, 3, 2, 2, 24, 0, 0)),
            Error::Corrupt("bmp: invalid planes")
        ));
        assert!(matches!(
            header_error(&dib(12, 3, 2, 0, 24, 0, 0)),
            Error::Corrupt("bmp: invalid planes")
        ));
    }

    #[test]
    fn rejects_unsupported_bit_depths() {
        for bpp in [0u16, 2, 3, 5, 7] {
            assert!(
                matches!(
                    header_error(&dib(40, 3, 2, 1, bpp, 0, 0)),
                    Error::Corrupt("bmp: invalid bit depth")
                ),
                "bpp {bpp}"
            );
        }
    }

    #[test]
    fn rejects_unknown_compression() {
        for compression in [7u32, 99] {
            assert!(
                matches!(
                    header_error(&dib(40, 3, 2, 1, 24, compression, 0)),
                    Error::Corrupt("bmp: invalid compression")
                ),
                "compression {compression}"
            );
        }
    }

    #[test]
    fn maps_unsupported_compressions() {
        for (compression, message) in [
            (6u32, "bmp: BI_ALPHABITFIELDS"),
            (11, "bmp: CMYK"),
            (12, "bmp: CMYK"),
            (13, "bmp: CMYK"),
        ] {
            match header_error(&dib(40, 3, 2, 1, 24, compression, 0)) {
                Error::UnsupportedFeature(feature) => assert_eq!(feature, message),
                other => panic!("expected UnsupportedFeature({message}), got {other:?}"),
            }
        }
    }

    #[test]
    fn accepts_embedded_jpeg_and_png_with_any_valid_or_zero_depth() {
        for compression in [4u32, 5] {
            for bpp in [0u16, 24] {
                let info = parse(&dib(40, 3, 2, 1, bpp, compression, 0));
                assert_eq!(info.compression, compression);
                assert_eq!(info.bit_count, bpp);
                assert_eq!((info.width, info.height), (3, 2));
            }
        }
    }

    #[test]
    fn rle_requires_matching_depth() {
        assert!(matches!(
            header_error(&dib(40, 3, 2, 1, 4, 1, 0)),
            Error::Corrupt("bmp: invalid compression")
        ));
        assert!(matches!(
            header_error(&dib(40, 3, 2, 1, 8, 2, 0)),
            Error::Corrupt("bmp: invalid compression")
        ));
        assert!(matches!(
            header_error(&dib(40, 3, -2, 1, 8, 1, 0)),
            Error::Corrupt("bmp: invalid compression")
        ));
    }

    #[test]
    fn bitfields_requires_16_or_32() {
        assert!(matches!(
            header_error(&dib(40, 3, 2, 1, 8, 3, 0)),
            Error::Corrupt("bmp: invalid compression")
        ));
    }

    #[test]
    fn reads_trailing_mask_block_for_40_byte_header() {
        let mut bytes = dib(40, 2, 2, 1, 32, 3, 0);
        bytes.extend_from_slice(&0x00FF_0000u32.to_le_bytes());
        bytes.extend_from_slice(&0x0000_FF00u32.to_le_bytes());
        bytes.extend_from_slice(&0x0000_00FFu32.to_le_bytes());
        let info = parse(&bytes);
        assert_eq!(info.palette_offset, 66);
        let masks = info.masks.expect("masks");
        assert_eq!(masks.red, 0x00FF_0000);
        assert_eq!(masks.green, 0x0000_FF00);
        assert_eq!(masks.blue, 0x0000_00FF);
        assert_eq!(masks.alpha, 0);
    }

    #[test]
    fn reads_inline_masks_for_v2_v3_v4_v5() {
        for size in [52u32, 56, 108, 124] {
            let mut bytes = dib(size, 2, 2, 1, 32, 3, 0);
            bytes[40..44].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
            bytes[44..48].copy_from_slice(&0x0000_FF00u32.to_le_bytes());
            bytes[48..52].copy_from_slice(&0x0000_00FFu32.to_le_bytes());
            if size >= 56 {
                bytes[52..56].copy_from_slice(&0xFF00_0000u32.to_le_bytes());
            }
            let info = parse(&bytes);
            assert_eq!(info.palette_offset, FILE_HEADER_LEN + size as usize);
            let masks = info.masks.expect("masks");
            assert_eq!(masks.red, 0x00FF_0000, "size {size}");
            assert_eq!(masks.green, 0x0000_FF00, "size {size}");
            assert_eq!(masks.blue, 0x0000_00FF, "size {size}");
            let expected_alpha = if size >= 56 { 0xFF00_0000 } else { 0 };
            assert_eq!(masks.alpha, expected_alpha, "size {size}");
        }
    }

    #[test]
    fn truncated_mask_block_is_truncated_data() {
        assert!(matches!(
            header_error(&dib(40, 2, 2, 1, 32, 3, 0)),
            Error::Corrupt("bmp: truncated data")
        ));
    }
}
