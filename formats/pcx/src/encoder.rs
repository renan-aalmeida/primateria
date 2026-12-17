//! PCX encoder: version 5, run-length encoded, one plane line at a time.

use primateria_core::{EncodeOptions, Encoder, Error, Object, PixelFormat, Result};

use crate::header::{HEADER_LEN, MANUFACTURER};

/// Writes `Gray8` as 8-bit with a grey VGA palette and every other format as
/// 24-bit RGB in 3 planes, alpha composited onto `EncodeOptions::background`.
/// DPI is written when the image has it, else 0 (unknown).
#[derive(Debug, Default, Clone, Copy)]
pub struct PcxEncoder;

impl Encoder for PcxEncoder {
    /// `ClassMismatch` for a non-image `Object`; `Corrupt("dimensions:
    /// zero")`; `LimitExceeded("pcx: dimension")` above 65536;
    /// `Corrupt("image buffer: size mismatch")` from `to_format`.
    fn encode(&self, obj: &Object, opts: &EncodeOptions) -> Result<Vec<u8>> {
        let image = obj.image()?;
        let buffer = &image.buffer;
        if buffer.width == 0 || buffer.height == 0 {
            return Err(Error::Corrupt("dimensions: zero"));
        }
        let too_big = |_| Error::LimitExceeded("pcx: dimension");
        let x_max = u16::try_from(buffer.width - 1).map_err(too_big)?;
        let y_max = u16::try_from(buffer.height - 1).map_err(too_big)?;
        let width = buffer.width as usize;
        // Scan lines hold an even number of bytes.
        let bytes_per_line = width + width % 2;

        let gray = buffer.format == PixelFormat::Gray8;
        let (planes, pixels) = if gray {
            (1, buffer.data.clone())
        } else {
            let rgba = buffer.to_format(PixelFormat::Rgba8)?;
            let background = opts.background();
            let pixels = rgba.data.as_chunks::<4>().0.iter();
            (3, pixels.flat_map(|&p| composite(p, background)).collect())
        };

        let mut out = Vec::with_capacity(HEADER_LEN + pixels.len() + 769);
        out.extend_from_slice(&[MANUFACTURER, 5, 1, 8, 0, 0, 0, 0]);
        out.extend_from_slice(&x_max.to_le_bytes());
        out.extend_from_slice(&y_max.to_le_bytes());
        let (h_dpi, v_dpi) = image.meta.dpi.map_or((0, 0), |(h, v)| {
            let round = |dpi: f32| dpi.round().clamp(0.0, f32::from(u16::MAX)) as u16;
            (round(h), round(v))
        });
        out.extend_from_slice(&h_dpi.to_le_bytes());
        out.extend_from_slice(&v_dpi.to_le_bytes());
        out.extend_from_slice(&[0; 49]); // EGA palette, reserved byte
        out.push(planes);
        out.extend_from_slice(&(bytes_per_line as u16).to_le_bytes());
        out.extend_from_slice(&[if gray { 2 } else { 1 }, 0]);
        out.resize(HEADER_LEN, 0);

        let channels = usize::from(planes);
        let mut plane_line = vec![0; bytes_per_line];
        for row in pixels.chunks_exact(width * channels) {
            for plane in 0..channels {
                for (x, byte) in plane_line[..width].iter_mut().enumerate() {
                    *byte = row[x * channels + plane];
                }
                rle(&mut out, &plane_line);
            }
        }
        if gray {
            out.push(12);
            out.extend((0..=255u8).flat_map(|v| [v; 3]));
        }
        Ok(out)
    }
}

/// Runs of up to 63; a lone byte of 0xC0 or more needs a run of 1.
fn rle(out: &mut Vec<u8>, line: &[u8]) {
    let mut i = 0;
    while i < line.len() {
        let value = line[i];
        let run = line[i..]
            .iter()
            .take(63)
            .take_while(|&&b| b == value)
            .count();
        if run > 1 || value >= 0xC0 {
            out.push(0xC0 | run as u8);
        }
        out.push(value);
        i += run;
    }
}

/// `(c*a + bg*(255-a) + 127) / 255` per channel, as the JPEG encoder does.
fn composite([r, g, b, a]: [u8; 4], background: [u8; 3]) -> [u8; 3] {
    let a = u32::from(a);
    let over = |c: u8, bg: u8| ((u32::from(c) * a + u32::from(bg) * (255 - a) + 127) / 255) as u8;
    [
        over(r, background[0]),
        over(g, background[1]),
        over(b, background[2]),
    ]
}
