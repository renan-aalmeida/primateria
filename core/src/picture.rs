//! Pictures inside documents. In the document IR they are `data:` URLs, as HTML
//! writes them, so that a picture goes along whatever the document becomes.

use crate::{base64, exif, Block, Inline, Result};

/// `bytes` as a `data:` URL; `None` when they are no image that [`kind`] knows.
pub fn to_url(bytes: &[u8]) -> Option<String> {
    let kind = kind(bytes)?;
    Some(format!(
        "data:image/{kind};base64,{}",
        base64::encode(bytes)
    ))
}

/// The bytes a `data:` URL holds; `None` for another address, or a damaged one.
pub fn from_url(url: &str) -> Option<Vec<u8>> {
    let (kind, data) = url.strip_prefix("data:")?.split_once(',')?;
    if kind.ends_with(";base64") {
        return base64::decode(data);
    }
    let mut out = Vec::with_capacity(data.len());
    let mut rest = data.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        let digit = |at: usize| char::from(*tail.get(at)?).to_digit(16);
        rest = tail;
        match (byte, digit(0), digit(1)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                rest = &tail[2..];
            }
            _ => out.push(byte),
        }
    }
    Some(out)
}

/// What comes after `image/` in the media type of `bytes`, by how they start.
pub fn kind(bytes: &[u8]) -> Option<&'static str> {
    Some(match bytes {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xFF, 0xD8, 0xFF, ..] => "jpeg",
        [b'G', b'I', b'F', b'8', ..] => "gif",
        [b'B', b'M', ..] => "bmp",
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => "tiff",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "webp",
        [0xD7, 0xCD, 0xC6, 0x9A, ..] => "x-wmf",
        [1, 0, 0, 0, ..] if bytes.get(40..44) == Some(b" EMF") => "x-emf",
        _ => {
            let start = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
            let start = start.trim_start_matches('\u{FEFF}').trim_start();
            if !(start.starts_with('<') && start.contains("<svg")) {
                return None;
            }
            "svg+xml"
        }
    })
}

/// The width and height in pixels, as stored, that a PNG, GIF, JPEG, EMF or WMF file
/// says it has: 96 to the inch for the last two. `None` for other files.
pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    let size = match kind(bytes)? {
        "png" => {
            let side = |at: usize| Some(u32::from_be_bytes(*bytes.get(at..)?.first_chunk()?));
            (side(16)?, side(20)?)
        }
        "gif" => {
            let side = |at: usize| Some(u16::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
            (side(6)?.into(), side(8)?.into())
        }
        "jpeg" => Jpeg::read(bytes).map(|jpeg| (jpeg.width, jpeg.height))?,
        // A frame in hundredths of a millimetre.
        "x-emf" => {
            let edge = |at: usize| Some(i32::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
            let side = |from, to| {
                let length = i64::from(edge(to)?) - i64::from(edge(from)?);
                u32::try_from(length * 96 / 2540).ok()
            };
            (side(24, 32)?, side(28, 36)?)
        }
        // A frame, and how many of its units make an inch.
        "x-wmf" => {
            let edge = |at: usize| Some(i16::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
            let inch = i32::from(edge(14)?).max(1);
            let side = |from, to| {
                let length = i32::from(edge(to)?) - i32::from(edge(from)?);
                u32::try_from(length * 96 / inch).ok()
            };
            (side(6, 10)?, side(8, 12)?)
        }
        _ => return None,
    };
    (size.0 > 0 && size.1 > 0).then_some(size)
}

/// A length as HTML, CSS, VML and ODF write it, such as `120`, `2.5cm` or `90pt`, in
/// 1/96 of an inch. `None` for none, one that depends on what is around it, such as
/// `50%`, and other text.
pub fn pixels(length: &str) -> Option<u32> {
    let length = length.trim();
    let number = length.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == ' ');
    let unit = match length[number.len()..].trim().to_ascii_lowercase().as_str() {
        "" | "px" => 1.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        _ => return None,
    };
    let pixels = (number.parse::<f64>().ok()? * unit).round() as u32;
    (pixels > 0).then_some(pixels)
}

/// The size to show a picture of `size` at when its document says this of it, as in
/// [`Inline::Image`]. A side it does not say keeps the proportions.
pub fn shown(size: (u32, u32), width: Option<u32>, height: Option<u32>) -> (u32, u32) {
    let side = |known: u32, from: u32, to: u32| {
        let side = f64::from(known) * f64::from(to) / f64::from(from.max(1));
        (side.round() as u32).max(1)
    };
    match (width, height) {
        (Some(width), Some(height)) => (width, height),
        (Some(width), None) => (width, side(width, size.0, size.1)),
        (None, Some(height)) => (side(height, size.1, size.0), height),
        (None, None) => size,
    }
}

/// `size` in pixels at `unit` a pixel, made smaller to fit in `room`.
pub fn fit((width, height): (u32, u32), unit: f64, room: (f64, f64)) -> (f64, f64) {
    let (width, height) = (f64::from(width) * unit, f64::from(height) * unit);
    let scale = (room.0 / width).min(room.1 / height).min(1.0);
    (width * scale, height * scale)
}

/// What a program that puts a JPEG file in another one, as it is, has to know.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Jpeg {
    /// In pixels, as stored.
    pub width: u32,
    /// In pixels, as stored.
    pub height: u32,
    /// 1 for gray, 3 for colour, 4 for CMYK.
    pub components: u8,
    /// How to turn it upright; see [`crate::Metadata::orientation`].
    pub orientation: u8,
    /// Written by Adobe's programs, whose CMYK is inverted.
    pub adobe: bool,
    /// The colour profile.
    pub icc: Option<Vec<u8>>,
}

impl Jpeg {
    /// `None` unless `bytes` are a JPEG file of 8 bits a sample, baseline or
    /// progressive.
    pub fn read(bytes: &[u8]) -> Option<Jpeg> {
        let mut jpeg = Jpeg {
            orientation: 1,
            ..Jpeg::default()
        };
        let mut icc: Vec<(u8, &[u8])> = Vec::new();
        let mut rest = bytes.strip_prefix(&[0xFF, 0xD8])?;
        loop {
            let marker = *rest.strip_prefix(&[0xFF])?.first()?;
            rest = &rest[1..];
            if marker == 0xFF {
                continue;
            }
            let length = usize::from(u16::from_be_bytes(*rest[1..].first_chunk()?));
            let data = rest.get(3..1 + length)?;
            rest = &rest[1 + length..];
            match marker {
                0xC0..=0xC2 => {
                    let &[8, h0, h1, w0, w1, components, ..] = data else {
                        return None;
                    };
                    jpeg.height = u16::from_be_bytes([h0, h1]).into();
                    jpeg.width = u16::from_be_bytes([w0, w1]).into();
                    jpeg.components = components;
                }
                // Other frames, and image data before any.
                0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return None,
                0xDA if jpeg.components == 0 => return None,
                0xDA | 0xD9 => break,
                0xE1 => {
                    if let Some(exif) = data.strip_prefix(b"Exif\0\0") {
                        jpeg.orientation = exif::orientation(exif).unwrap_or(1);
                    }
                }
                0xE2 => {
                    if let Some([number, _count, data @ ..]) = data.strip_prefix(b"ICC_PROFILE\0") {
                        icc.push((*number, data));
                    }
                }
                0xEE => jpeg.adobe |= data.starts_with(b"Adobe"),
                _ => {}
            }
        }
        icc.sort_by_key(|(number, _)| *number);
        if !icc.is_empty() {
            jpeg.icc = Some(icc.iter().flat_map(|(_, data)| *data).copied().collect());
        }
        Some(jpeg)
    }
}

/// Calls `change` for each [`Inline::Image`] in `blocks`, in reading order.
pub fn each_image(
    blocks: &mut [Block],
    change: &mut impl FnMut(&mut Inline) -> Result<()>,
) -> Result<()> {
    for block in blocks {
        match block {
            Block::Paragraph(content) | Block::Heading { content, .. } => inlines(content, change)?,
            Block::Quote(blocks) => each_image(blocks, change)?,
            Block::List { items, .. } => {
                for item in items {
                    each_image(item, change)?;
                }
            }
            Block::Table(table) => {
                for cell in table.rows.iter_mut().flatten() {
                    inlines(cell, change)?;
                }
            }
            Block::ThematicBreak | Block::Code { .. } => {}
        }
    }
    Ok(())
}

fn inlines(
    content: &mut [Inline],
    change: &mut impl FnMut(&mut Inline) -> Result<()>,
) -> Result<()> {
    for inline in content {
        match inline {
            Inline::Image { .. } => change(inline)?,
            Inline::Emphasis(content) | Inline::Strong(content) | Inline::Link { content, .. } => {
                inlines(content, change)?
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A JPEG up to its image data: EXIF that turns it, a profile in two pieces that
    /// come in the wrong order, and a frame.
    fn jpeg(frame: u8, bits: u8) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8];
        let mut segment = |marker: u8, data: &[u8]| {
            out.extend([0xFF, 0xFF, marker]);
            out.extend((data.len() as u16 + 2).to_be_bytes());
            out.extend(data);
        };
        let mut exif = b"Exif\0\0MM\0*\0\0\0\x08\0\x01".to_vec();
        exif.extend([0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0]);
        segment(0xE1, &exif);
        segment(0xE2, b"ICC_PROFILE\0\x02\x02lo");
        segment(0xE2, b"ICC_PROFILE\0\x01\x02hel");
        segment(
            frame,
            &[bits, 0, 7, 1, 4, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1],
        );
        segment(0xDA, &[3, 1, 0, 2, 17, 3, 17, 0, 63, 0]);
        out
    }

    #[test]
    fn a_jpeg_says_what_it_is() {
        let expected = Jpeg {
            width: 260,
            height: 7,
            components: 3,
            orientation: 6,
            adobe: false,
            icc: Some(b"hello".to_vec()),
        };
        assert_eq!(Jpeg::read(&jpeg(0xC0, 8)), Some(expected.clone()));
        assert_eq!(Jpeg::read(&jpeg(0xC2, 8)), Some(expected));
        assert_eq!(size(&jpeg(0xC2, 8)), Some((260, 7)));
        // Lossless, 12 bits, and cut anywhere.
        assert_eq!(Jpeg::read(&jpeg(0xC3, 8)), None);
        assert_eq!(Jpeg::read(&jpeg(0xC1, 12)), None);
        let whole = jpeg(0xC0, 8);
        for end in 0..whole.len() {
            assert_eq!(Jpeg::read(&whole[..end]), None, "{end}");
        }
    }

    #[test]
    fn urls_hold_bytes() {
        let gif = b"GIF89a\x03\0\x02\0\0\0\0";
        let url = to_url(gif).unwrap();
        assert!(url.starts_with("data:image/gif;base64,R0lGODlh"));
        assert_eq!(from_url(&url).as_deref(), Some(&gif[..]));
        assert_eq!(size(gif), Some((3, 2)));

        let svg = from_url("data:image/svg+xml;utf8,%3Csvg width=%222%22/>%2").unwrap();
        assert_eq!(svg, b"<svg width=\"2\"/>%2");
        assert_eq!(kind(&svg), Some("svg+xml"));

        assert_eq!(from_url("https://a.b/c.png"), None);
        assert_eq!(from_url("data:image/png;base64,!"), None);
        assert_eq!(to_url(b"text"), None);
        assert_eq!(kind(b""), None);
    }

    #[test]
    fn metafiles_say_their_size() {
        let mut emf = vec![0; 44];
        emf[0] = 1;
        for (at, edge) in [(24, -2540_i32), (28, 0), (32, 2540), (36, 1270)] {
            emf[at..at + 4].copy_from_slice(&edge.to_le_bytes());
        }
        emf[40..].copy_from_slice(b" EMF");
        assert_eq!(size(&emf), Some((192, 48)));
        let mut wmf = vec![0xD7, 0xCD, 0xC6, 0x9A, 0, 0];
        for edge in [0_i16, -1440, 720, 1440, 1440] {
            wmf.extend(edge.to_le_bytes());
        }
        assert_eq!(size(&wmf), Some((48, 192)));
        // Inside out, and cut.
        wmf[6..8].copy_from_slice(&1000_i16.to_le_bytes());
        assert_eq!(size(&wmf), None);
        assert_eq!(size(&emf[..43]), None);
    }

    #[test]
    fn lengths_in_pixels() {
        let lengths = [
            ("120", 120),
            (" 120.4px ", 120),
            ("1in", 96),
            ("2.54CM", 96),
            ("25.4 mm", 96),
            ("90pt", 120),
            ("2pc", 32),
            ("1e99px", u32::MAX),
        ];
        for (length, expected) in lengths {
            assert_eq!(pixels(length), Some(expected), "{length}");
        }
        for length in [
            "", "0", "0.2px", "-5", "50%", "auto", "3em", "NaN", "10vw", "é",
        ] {
            assert_eq!(pixels(length), None, "{length}");
        }
    }

    #[test]
    fn a_side_that_is_not_said_keeps_the_proportions() {
        assert_eq!(shown((40, 20), None, None), (40, 20));
        assert_eq!(shown((40, 20), Some(100), None), (100, 50));
        assert_eq!(shown((40, 20), None, Some(100)), (200, 100));
        assert_eq!(shown((40, 20), Some(7), Some(9)), (7, 9));
        assert_eq!(shown((40, 1), Some(3), None), (3, 1));
        let most = u32::MAX;
        assert_eq!(shown((0, 1), Some(most), None), (most, most));
    }

    #[test]
    fn a_picture_shrinks_but_does_not_grow() {
        assert_eq!(fit((100, 50), 0.75, (450.0, 600.0)), (75.0, 37.5));
        assert_eq!(fit((1000, 500), 1.0, (100.0, 600.0)), (100.0, 50.0));
        assert_eq!(fit((100, 1000), 1.0, (450.0, 500.0)), (50.0, 500.0));
    }
}
