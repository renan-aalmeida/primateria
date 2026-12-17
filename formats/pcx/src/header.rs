//! The 128-byte PCX header.

use primateria_core::{Error, Result};

pub(crate) const HEADER_LEN: usize = 128;
pub(crate) const MANUFACTURER: u8 = 0x0A;

#[derive(Debug, Clone)]
pub(crate) struct Header {
    pub rle: bool,
    pub bits: u8,
    pub planes: u8,
    pub width: u32,
    pub height: u32,
    pub dpi: Option<(f32, f32)>,
    /// The header's 16-colour (EGA) palette, RGB.
    pub ega: [[u8; 3]; 16],
    /// Bytes of one plane of one scan line.
    pub bytes_per_line: usize,
}

fn le16(input: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([input[at], input[at + 1]])
}

/// Errors: `Corrupt("pcx: ...")` for a short input, a wrong manufacturer
/// byte, version or encoding, an inverted window or a scan line shorter than
/// the width; `UnsupportedFeature("pcx: ...")` for a depth and plane count
/// pair outside the module's list.
pub(crate) fn parse(input: &[u8]) -> Result<Header> {
    if input.len() < HEADER_LEN {
        return Err(Error::Corrupt("pcx: truncated header"));
    }
    if input[0] != MANUFACTURER || !matches!(input[1], 0 | 2 | 3 | 4 | 5) || input[2] > 1 {
        return Err(Error::Corrupt("pcx: not a PCX header"));
    }
    let (bits, planes) = (input[3], input[65]);
    if !matches!(bits, 1 | 2 | 4 | 8) || !(1..=4).contains(&planes) {
        return Err(Error::Corrupt("pcx: not a PCX header"));
    }
    if !matches!((bits, planes), (_, 1) | (1, _) | (8, 3 | 4)) {
        return Err(Error::UnsupportedFeature("pcx: depth and plane count"));
    }
    let (x_min, y_min, x_max, y_max) = (
        le16(input, 4),
        le16(input, 6),
        le16(input, 8),
        le16(input, 10),
    );
    if x_max < x_min || y_max < y_min {
        return Err(Error::Corrupt("pcx: inverted image window"));
    }
    let width = u32::from(x_max - x_min) + 1;
    let height = u32::from(y_max - y_min) + 1;
    let bytes_per_line = usize::from(le16(input, 66));
    if (bytes_per_line as u64) * 8 < u64::from(width) * u64::from(bits) {
        return Err(Error::Corrupt("pcx: scan line shorter than the width"));
    }
    let (h_dpi, v_dpi) = (le16(input, 12), le16(input, 14));
    // ffmpeg stores the pixel aspect ratio here (1, 1) and old writers the
    // screen size (640, 480): only equal values of 10 and up read as DPI.
    let dpi = (h_dpi == v_dpi && h_dpi >= 10).then(|| (f32::from(h_dpi), f32::from(v_dpi)));
    let mut ega = [[0; 3]; 16];
    for (i, entry) in ega.iter_mut().enumerate() {
        entry.copy_from_slice(&input[16 + 3 * i..19 + 3 * i]);
    }
    Ok(Header {
        rle: input[2] == 1,
        bits,
        planes,
        width,
        height,
        dpi,
        ega,
        bytes_per_line,
    })
}
