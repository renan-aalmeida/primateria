//! Header parsing shared by the probe and the decoder, and the tokenizer the
//! decoder reuses for plain (ASCII) rasters.

use primateria_core::{Error, PixelFormat, Result};

pub(crate) const TRUNCATED: Error = Error::Corrupt("pnm: truncated");
const BAD_SIGNATURE: Error = Error::Corrupt("pnm: bad signature");
const INVALID_NUMBER: Error = Error::Corrupt("pnm: invalid number");
const INVALID_HEADER: Error = Error::Corrupt("pnm: invalid header");
const INVALID_PAM_HEADER: Error = Error::Corrupt("pnm: invalid PAM header");

/// What the decoder needs from a P1-P7 header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    /// The digit after `P`: `1`-`3` are plain (ASCII), `4`-`7` binary;
    /// `1` and `4` are bitmaps.
    pub magic: u8,
    pub width: u32,
    pub height: u32,
    /// 1..=65535; 1 for bitmaps.
    pub maxval: u32,
    pub format: PixelFormat,
    /// Offset of the first raster byte.
    pub data_start: usize,
}

/// The digit after `P` when the input starts `P1`-`P7` and one whitespace byte.
pub(crate) fn magic(input: &[u8]) -> Option<u8> {
    match *input {
        [b'P', digit @ b'1'..=b'7', space, ..] if is_space(space) => Some(digit),
        _ => None,
    }
}

/// C `isspace`, as Netpbm uses it.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// `Corrupt("pnm: bad signature")` without `P1`-`P7` and a whitespace byte;
/// `Corrupt("pnm: truncated")` when the input ends inside the header;
/// `Corrupt("pnm: invalid number")` for a non-digit or a value above `u32`;
/// `Corrupt("pnm: invalid header")` when no whitespace byte follows the last
/// header number; `Corrupt("pnm: invalid PAM header")` for a malformed P7
/// header; `UnsupportedFeature("pnm: PAM tuple type")` for a DEPTH/TUPLTYPE
/// pair other than grey, grey+alpha, RGB or RGBA;
/// `Corrupt("dimensions: zero")`; `Corrupt("pnm: invalid maxval")` outside
/// 1..=65535.
pub(crate) fn parse_header(input: &[u8]) -> Result<Header> {
    let magic = magic(input).ok_or(BAD_SIGNATURE)?;
    if magic == b'7' {
        return parse_pam(input);
    }
    let mut cursor = Cursor { input, pos: 2 };
    let width = cursor.number()?;
    let height = cursor.number()?;
    let (maxval, format) = match magic {
        b'1' | b'4' => (1, PixelFormat::Gray8),
        b'2' | b'5' => (cursor.number()?, PixelFormat::Gray8),
        _ => (cursor.number()?, PixelFormat::Rgb8),
    };
    // One whitespace byte ends the header. A comment here ends at its line
    // end, and that byte is the one (as in libnetpbm).
    cursor.skip_comment();
    match cursor.peek() {
        Some(byte) if is_space(byte) => cursor.pos += 1,
        Some(_) => return Err(INVALID_HEADER),
        None => return Err(TRUNCATED),
    }
    validate(Header {
        magic,
        width,
        height,
        maxval,
        format,
        data_start: cursor.pos,
    })
}

/// P7: `KEYWORD value` lines up to `ENDHDR`; the raster starts after its
/// newline. Blank lines and `#` comments are skipped.
fn parse_pam(input: &[u8]) -> Result<Header> {
    let mut pos = 2;
    let (mut width, mut height, mut depth, mut maxval) = (None, None, None, None);
    let mut tupltype: Option<&[u8]> = None;
    loop {
        let rest = input.get(pos..).unwrap_or_default();
        let end = rest
            .iter()
            .position(|&byte| byte == b'\n')
            .ok_or(TRUNCATED)?;
        pos += end + 1;
        let line = rest.get(..end).unwrap_or_default();
        let line = line.split(|&byte| byte == b'#').next().unwrap_or_default();
        let mut tokens = line.split(|&byte| is_space(byte)).filter(|t| !t.is_empty());
        let (Some(keyword), value, extra) = (tokens.next(), tokens.next(), tokens.next()) else {
            continue;
        };
        let field = match keyword {
            b"ENDHDR" if value.is_none() => break,
            b"WIDTH" => &mut width,
            b"HEIGHT" => &mut height,
            b"DEPTH" => &mut depth,
            b"MAXVAL" => &mut maxval,
            b"TUPLTYPE" => {
                // Repeated TUPLTYPE lines concatenate, and a multi-word type
                // is none of ours: both end up unsupported.
                tupltype = Some(match (tupltype, value, extra) {
                    (None, Some(name), None) => name,
                    _ => &b""[..],
                });
                continue;
            }
            _ => return Err(INVALID_PAM_HEADER),
        };
        match (*field, value.and_then(parse_u32), extra) {
            (None, Some(number), None) => *field = Some(number),
            _ => return Err(INVALID_PAM_HEADER),
        }
    }
    let (Some(width), Some(height), Some(depth), Some(maxval)) = (width, height, depth, maxval)
    else {
        return Err(INVALID_PAM_HEADER);
    };
    let format = match (tupltype, depth) {
        (None | Some(b"BLACKANDWHITE" | b"GRAYSCALE"), 1) => PixelFormat::Gray8,
        (None | Some(b"BLACKANDWHITE_ALPHA" | b"GRAYSCALE_ALPHA"), 2) => PixelFormat::GrayAlpha8,
        (None | Some(b"RGB"), 3) => PixelFormat::Rgb8,
        (None | Some(b"RGB_ALPHA"), 4) => PixelFormat::Rgba8,
        _ => return Err(Error::UnsupportedFeature("pnm: PAM tuple type")),
    };
    validate(Header {
        magic: b'7',
        width,
        height,
        maxval,
        format,
        data_start: pos,
    })
}

fn validate(header: Header) -> Result<Header> {
    if header.width == 0 || header.height == 0 {
        return Err(Error::Corrupt("dimensions: zero"));
    }
    if !(1..=65535).contains(&header.maxval) {
        return Err(Error::Corrupt("pnm: invalid maxval"));
    }
    Ok(header)
}

/// `None` unless `digits` is one or more ASCII digits whose value fits `u32`.
fn parse_u32(digits: &[u8]) -> Option<u32> {
    if digits.is_empty() {
        return None;
    }
    digits.iter().try_fold(0u32, |value, &byte| {
        let digit = byte.checked_sub(b'0').filter(|digit| *digit <= 9)?;
        value.checked_mul(10)?.checked_add(u32::from(digit))
    })
}

/// Reads whitespace-separated tokens; `#` up to the line end counts as
/// whitespace wherever whitespace is allowed.
pub(crate) struct Cursor<'a> {
    input: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(input: &'a [u8]) -> Self {
        Cursor { input, pos: 0 }
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
    }

    /// Skips a `#` comment up to, not including, its `\n` or `\r`.
    fn skip_comment(&mut self) {
        if self.peek() == Some(b'#') {
            while !matches!(self.peek(), None | Some(b'\n' | b'\r')) {
                self.pos += 1;
            }
        }
    }

    fn skip_space(&mut self) {
        loop {
            self.skip_comment();
            match self.peek() {
                Some(byte) if is_space(byte) => self.pos += 1,
                _ => return,
            }
        }
    }

    /// The next byte that is not whitespace or comment: a plain PBM bit.
    pub(crate) fn next_byte(&mut self) -> Option<u8> {
        self.skip_space();
        let byte = self.peek()?;
        self.pos += 1;
        Some(byte)
    }

    /// An unsigned decimal after whitespace and comments.
    /// `Corrupt("pnm: truncated")` at the end of input;
    /// `Corrupt("pnm: invalid number")` for a non-digit or a value above `u32`.
    pub(crate) fn number(&mut self) -> Result<u32> {
        self.skip_space();
        let start = self.pos;
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.pos += 1;
        }
        if start == self.pos && self.peek().is_none() {
            return Err(TRUNCATED);
        }
        parse_u32(self.input.get(start..self.pos).unwrap_or_default()).ok_or(INVALID_NUMBER)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(input: &[u8]) -> Header {
        parse_header(input).expect("valid header")
    }

    #[test]
    fn parses_each_classic_magic() {
        for (input, magic, maxval, format) in [
            (&b"P1 3 2\n"[..], b'1', 1, PixelFormat::Gray8),
            (b"P2 3 2 15\n", b'2', 15, PixelFormat::Gray8),
            (b"P3 3 2 100\n", b'3', 100, PixelFormat::Rgb8),
            (b"P4 3 2\n", b'4', 1, PixelFormat::Gray8),
            (b"P5 3 2 65535\n", b'5', 65535, PixelFormat::Gray8),
            (b"P6 3 2 255\n", b'6', 255, PixelFormat::Rgb8),
        ] {
            let parsed = header(input);
            assert_eq!(parsed.magic, magic);
            assert_eq!((parsed.width, parsed.height), (3, 2));
            assert_eq!(parsed.maxval, maxval);
            assert_eq!(parsed.format, format);
            assert_eq!(parsed.data_start, input.len());
        }
    }

    #[test]
    fn comments_and_odd_whitespace_separate_tokens() {
        let input = b"P6\r# c1\n\t12# right after a digit\n\x0b\x0c34 #c\r255\nRASTER";
        let parsed = header(input);
        assert_eq!((parsed.width, parsed.height, parsed.maxval), (12, 34, 255));
        assert_eq!(&input[parsed.data_start..], b"RASTER");
    }

    #[test]
    fn a_comment_after_maxval_ends_with_the_one_whitespace_byte() {
        let input = b"P5 1 1 255# comment\n\n";
        assert_eq!(&input[header(input).data_start..], b"\n");
    }

    #[test]
    fn only_one_whitespace_byte_follows_the_header() {
        let input = b"P5 1 1 255\n\n\n";
        assert_eq!(header(input).data_start, 11);
    }

    #[test]
    fn rejects_bad_headers() {
        for (input, expected) in [
            (&b"P6"[..], "pnm: bad signature"),
            (b"P8 1 1 255\n", "pnm: bad signature"),
            (b"P6x1 1 255\n", "pnm: bad signature"),
            (b"P6 1 1 255", "pnm: truncated"),
            (b"P6 1 1", "pnm: truncated"),
            (b"P6 1 1 255# comment", "pnm: truncated"),
            (b"P6 1x 1 255\n", "pnm: invalid number"),
            (b"P6 -1 1 255\n", "pnm: invalid number"),
            (b"P6 4294967296 1 255\n", "pnm: invalid number"),
            (b"P2 99999999999999999999 1 255\n", "pnm: invalid number"),
            (b"P6 1 1 255x", "pnm: invalid header"),
            (b"P6 0 1 255\n", "dimensions: zero"),
            (b"P6 1 1 0\n", "pnm: invalid maxval"),
            (b"P6 1 1 65536\n", "pnm: invalid maxval"),
        ] {
            match parse_header(input) {
                Err(Error::Corrupt(message)) => assert_eq!(message, expected, "{input:?}"),
                other => panic!("{input:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn parses_pam_headers() {
        let input = b"P7\n# comment\nWIDTH 4\n\n  HEIGHT\t3 # trailing\nDEPTH 4\nMAXVAL 65535\nTUPLTYPE RGB_ALPHA\nENDHDR\nRASTER";
        let parsed = header(input);
        assert_eq!((parsed.width, parsed.height, parsed.maxval), (4, 3, 65535));
        assert_eq!(parsed.format, PixelFormat::Rgba8);
        assert_eq!(&input[parsed.data_start..], b"RASTER");
    }

    fn pam(depth: u32, tupltype: Option<&str>) -> Result<Header> {
        let tupltype = tupltype.map_or(String::new(), |name| format!("TUPLTYPE {name}\n"));
        let input = format!("P7\nWIDTH 1\nHEIGHT 1\nDEPTH {depth}\nMAXVAL 1\n{tupltype}ENDHDR\n");
        parse_header(input.as_bytes())
    }

    #[test]
    fn pam_tuple_types_and_inferred_depths() {
        for (depth, tupltype, format) in [
            (1, Some("BLACKANDWHITE"), PixelFormat::Gray8),
            (1, Some("GRAYSCALE"), PixelFormat::Gray8),
            (2, Some("BLACKANDWHITE_ALPHA"), PixelFormat::GrayAlpha8),
            (2, Some("GRAYSCALE_ALPHA"), PixelFormat::GrayAlpha8),
            (3, Some("RGB"), PixelFormat::Rgb8),
            (4, Some("RGB_ALPHA"), PixelFormat::Rgba8),
            (1, None, PixelFormat::Gray8),
            (2, None, PixelFormat::GrayAlpha8),
            (3, None, PixelFormat::Rgb8),
            (4, None, PixelFormat::Rgba8),
        ] {
            assert_eq!(pam(depth, tupltype).unwrap().format, format, "{tupltype:?}");
        }
    }

    #[test]
    fn other_pam_tuple_types_are_unsupported() {
        for (depth, tupltype) in [
            (0, None),
            (5, None),
            (3, Some("GRAYSCALE")),
            (4, Some("RGB")),
            (3, Some("RGB_ALPHA")),
            (4, Some("CMYK")),
            (1, Some("grayscale")),
            (3, Some("RGB RGB")),
            (1, Some("")),
        ] {
            assert!(
                matches!(
                    pam(depth, tupltype),
                    Err(Error::UnsupportedFeature("pnm: PAM tuple type"))
                ),
                "{depth} {tupltype:?}"
            );
        }
        let twice =
            b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 3\nMAXVAL 1\nTUPLTYPE RGB\nTUPLTYPE RGB\nENDHDR\n";
        assert!(matches!(
            parse_header(twice),
            Err(Error::UnsupportedFeature(_))
        ));
    }

    #[test]
    fn rejects_malformed_pam_headers() {
        for input in [
            &b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 1\nENDHDR\n"[..],
            b"P7\nWIDTH 1\nWIDTH 1\nHEIGHT 1\nDEPTH 1\nMAXVAL 1\nENDHDR\n",
            b"P7\nWIDTH 1 2\nHEIGHT 1\nDEPTH 1\nMAXVAL 1\nENDHDR\n",
            b"P7\nWIDTH\nHEIGHT 1\nDEPTH 1\nMAXVAL 1\nENDHDR\n",
            b"P7\nWIDTH 99999999999999999999\nHEIGHT 1\nDEPTH 1\nMAXVAL 1\nENDHDR\n",
            b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 1\nMAXVAL 1\nCOLOUR 3\nENDHDR\n",
            b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 1\nMAXVAL 1\nENDHDR now\n",
        ] {
            assert!(
                matches!(
                    parse_header(input),
                    Err(Error::Corrupt("pnm: invalid PAM header"))
                ),
                "{input:?}"
            );
        }
        assert!(matches!(
            parse_header(b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 1\nMAXVAL 1\nENDHDR"),
            Err(Error::Corrupt("pnm: truncated"))
        ));
        assert!(matches!(
            parse_header(b"P7\nWIDTH 1\nHEIGHT 1\nDEPTH 1\nMAXVAL 0\nENDHDR\n"),
            Err(Error::Corrupt("pnm: invalid maxval"))
        ));
    }
}
