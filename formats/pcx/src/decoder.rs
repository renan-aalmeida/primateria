//! PCX decoder: run-length data, planes and palettes.

use primateria_core::{
    DecodeContext, Decoder, Error, Image, ImageBuffer, Object, PixelFormat, Result,
};

use crate::header::{parse, Header, HEADER_LEN};

const TOO_BIG: Error = Error::LimitExceeded("pixels");
const TRUNCATED: Error = Error::Corrupt("pcx: truncated pixel data");

/// Decodes into `Rgb8`/`Rgba8` (8-bit, 3 or 4 planes) or, for palette
/// images, `Gray8` when every colour used is grey and `Rgb8` otherwise.
///
/// Errors: those of the header, core's `LimitExceeded("input bytes" |
/// "dimension" | "pixels")`, `Corrupt("pcx: truncated pixel data")`.
#[derive(Debug, Default, Clone, Copy)]
pub struct PcxDecoder;

impl Decoder for PcxDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let header = parse(input)?;
        limits.check_dimensions(header.width, header.height)?;
        let (width, height) = (header.width as usize, header.height as usize);
        let line = header.bytes_per_line * usize::from(header.planes);
        let raw_len = line.checked_mul(height).ok_or(TOO_BIG)?;
        // A run expands to at most 63 bytes, so no input can fill more than that.
        if raw_len / 63 > input.len() {
            return Err(TRUNCATED);
        }
        let raw = unpack(&input[HEADER_LEN..], raw_len, header.rle)?;

        let buffer = if header.bits == 8 && header.planes > 1 {
            let channels = usize::from(header.planes);
            let mut data = Vec::with_capacity(width * height * channels);
            for row in raw.chunks_exact(line) {
                for x in 0..width {
                    for plane in 0..channels {
                        data.push(row[plane * header.bytes_per_line + x]);
                    }
                }
            }
            let format = if channels == 3 {
                PixelFormat::Rgb8
            } else {
                PixelFormat::Rgba8
            };
            ImageBuffer::new(header.width, header.height, format, data)?
        } else {
            let palette = palette(input, &header);
            let mut indices = Vec::with_capacity(width * height);
            for row in raw.chunks_exact(line) {
                indices.extend((0..width).map(|x| index(row, &header, x)));
            }
            let used = |i: &u8| palette[usize::from(*i)];
            if indices.iter().map(used).all(|[r, g, b]| r == g && g == b) {
                let data = indices.iter().map(|i| used(i)[0]).collect();
                ImageBuffer::new(header.width, header.height, PixelFormat::Gray8, data)?
            } else {
                let data = indices.iter().flat_map(used).collect();
                ImageBuffer::new(header.width, header.height, PixelFormat::Rgb8, data)?
            }
        };
        let mut image = Image::new(buffer);
        image.meta.dpi = header.dpi;
        Ok(Object::Image(image))
    }
}

/// `len` bytes of pixel data. Runs may cross scan lines (some writers do
/// that); a run past the last byte is cut off, as the reference's own reader
/// does.
fn unpack(data: &[u8], len: usize, rle: bool) -> Result<Vec<u8>> {
    if !rle {
        return data.get(..len).map(<[u8]>::to_vec).ok_or(TRUNCATED);
    }
    let mut out = Vec::with_capacity(len);
    let mut bytes = data.iter();
    while out.len() < len {
        let &byte = bytes.next().ok_or(TRUNCATED)?;
        if byte >= 0xC0 {
            let &value = bytes.next().ok_or(TRUNCATED)?;
            let run = usize::from(byte & 0x3F).min(len - out.len());
            out.resize(out.len() + run, value);
        } else {
            out.push(byte);
        }
    }
    Ok(out)
}

/// Pixel `x`'s palette index in one scan line.
fn index(row: &[u8], header: &Header, x: usize) -> u8 {
    if header.planes == 1 {
        let bits = usize::from(header.bits);
        let bit = x * bits;
        let shift = 8 - bits - bit % 8;
        (row[bit / 8] >> shift) & ((1u16 << bits) - 1) as u8
    } else {
        // One bit per plane, plane 0 the lowest.
        (0..usize::from(header.planes)).fold(0, |value, plane| {
            let byte = row[plane * header.bytes_per_line + x / 8];
            value | ((byte >> (7 - x % 8)) & 1) << plane
        })
    }
}

/// 256 RGB entries: black and white for 1-bit, the header's palette up to 16
/// colours, and for 8-bit the VGA palette that follows marker 12 at the end
/// of the file, or a grey ramp when there is none.
fn palette(input: &[u8], header: &Header) -> Vec<[u8; 3]> {
    let mut palette = vec![[0; 3]; 256];
    match (header.bits, header.planes) {
        (1, 1) => palette[1] = [255; 3],
        (8, 1) => {
            let vga = input
                .len()
                .checked_sub(769)
                .filter(|&at| at >= HEADER_LEN && input[at] == 12)
                .map(|at| &input[at + 1..]);
            for (i, entry) in palette.iter_mut().enumerate() {
                *entry = match vga {
                    Some(vga) => [vga[3 * i], vga[3 * i + 1], vga[3 * i + 2]],
                    None => [i as u8; 3],
                };
            }
        }
        _ => palette[..16].copy_from_slice(&header.ega),
    }
    palette
}
