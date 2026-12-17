//! PSD decoder: the header, the sections before the image data, and the
//! composite's planes.

use primateria_core::exif;
use primateria_core::{
    DecodeContext, Decoder, Error, Image, ImageBuffer, Metadata, Object, PixelFormat, Result,
};

use crate::{packbits, SIGNATURE};

const END: Error = Error::Corrupt("psd: truncated file");

const BITMAP: u16 = 0;
const GRAYSCALE: u16 = 1;
const INDEXED: u16 = 2;
const RGB: u16 = 3;
const DUOTONE: u16 = 8;

/// Decodes the composite image into `Gray8`/`GrayAlpha8` (bitmap, grayscale,
/// duotone), `Rgb8`/`Rgba8` (RGB, indexed); 16-bit samples round with
/// `(v + 128) / 257`.
///
/// Errors: core's `LimitExceeded("input bytes" | "dimension" | "pixels")`;
/// `UnsupportedFeature("psd: ...")` for CMYK, Lab and multichannel modes,
/// 32-bit samples and ZIP compression; `Corrupt("psd: ...")` for a malformed
/// header, section or scan line.
#[derive(Debug, Default, Clone, Copy)]
pub struct PsdDecoder;

/// A big-endian cursor over the whole file.
struct Reader<'a> {
    input: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(len).ok_or(END)?;
        let bytes = self.input.get(self.at..end).ok_or(END)?;
        self.at = end;
        Ok(bytes)
    }

    fn uint(&mut self, len: usize) -> Result<u64> {
        Ok(self
            .bytes(len)?
            .iter()
            .fold(0, |n, &b| n << 8 | u64::from(b)))
    }

    /// A section: its length (4 bytes, or 8 for PSB's layer section) and body.
    fn section(&mut self, wide: bool) -> Result<&'a [u8]> {
        let len = self.uint(if wide { 8 } else { 4 })?;
        self.bytes(usize::try_from(len).map_err(|_| END)?)
    }
}

impl Decoder for PsdDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let limits = ctx.limits();
        limits.check_input_len(input.len())?;
        let mut r = Reader { input, at: 0 };
        if r.bytes(4)? != SIGNATURE {
            return Err(Error::Corrupt("psd: no 8BPS signature"));
        }
        let psb = match r.uint(2)? {
            1 => false,
            2 => true,
            _ => return Err(Error::Corrupt("psd: unknown version")),
        };
        r.bytes(6)?;
        let channels = r.uint(2)? as usize;
        let height = r.uint(4)? as u32;
        let width = r.uint(4)? as u32;
        let depth = r.uint(2)? as u16;
        let mode = r.uint(2)? as u16;
        let max_side = if psb { 300_000 } else { 30_000 };
        if !(1..=56).contains(&channels)
            || width == 0
            || height == 0
            || width > max_side
            || height > max_side
        {
            return Err(Error::Corrupt("psd: invalid header"));
        }
        limits.check_dimensions(width, height)?;
        let colour = match mode {
            BITMAP | GRAYSCALE | DUOTONE | INDEXED => 1,
            RGB => 3,
            4 => return Err(Error::UnsupportedFeature("psd: CMYK")),
            7 => return Err(Error::UnsupportedFeature("psd: multichannel")),
            9 => return Err(Error::UnsupportedFeature("psd: Lab")),
            _ => return Err(Error::Corrupt("psd: unknown colour mode")),
        };
        match (mode, depth) {
            (BITMAP, 1)
            | (GRAYSCALE | DUOTONE | INDEXED | RGB, 8)
            | (GRAYSCALE | DUOTONE | RGB, 16) => {}
            (_, 32) => return Err(Error::UnsupportedFeature("psd: 32-bit samples")),
            _ => return Err(Error::Corrupt("psd: depth does not fit the colour mode")),
        }
        if channels < colour {
            return Err(Error::Corrupt(
                "psd: fewer channels than the colour mode needs",
            ));
        }

        let colour_data = r.section(false)?;
        let resources = r.section(false)?;
        let layers = r.section(psb)?;
        let alpha = channels > colour && mode != INDEXED && negative_layer_count(layers, psb);
        let wanted = colour + usize::from(alpha);

        let compression = r.uint(2)?;
        let row_len = (width as usize * usize::from(depth)).div_ceil(8);
        let plane_len = row_len
            .checked_mul(height as usize)
            .ok_or(Error::LimitExceeded("pixels"))?;
        let planes = match compression {
            0 => {
                let data = r.bytes(plane_len.checked_mul(wanted).ok_or(END)?)?;
                data.chunks_exact(plane_len).map(<[u8]>::to_vec).collect()
            }
            1 => {
                // A packed row of n bytes takes at least 2 bytes per 128.
                if plane_len.saturating_mul(wanted) / 64 > input.len() {
                    return Err(END);
                }
                let count_size = if psb { 4 } else { 2 };
                let rows = channels * height as usize;
                let mut counts = r
                    .bytes(rows.checked_mul(count_size).ok_or(END)?)?
                    .chunks_exact(count_size);
                let mut planes = Vec::with_capacity(wanted);
                for _ in 0..wanted {
                    let mut plane = vec![0; plane_len];
                    for row in plane.chunks_exact_mut(row_len) {
                        let count = counts
                            .next()
                            .expect("one count per row")
                            .iter()
                            .fold(0, |n, &b| n << 8 | usize::from(b));
                        packbits::unpack(r.bytes(count)?, row)
                            .ok_or(Error::Corrupt("psd: bad PackBits scan line"))?;
                    }
                    planes.push(plane);
                }
                planes
            }
            2 | 3 => return Err(Error::UnsupportedFeature("psd: ZIP-compressed image data")),
            _ => return Err(Error::Corrupt("psd: unknown compression")),
        };

        let samples: Vec<Vec<u8>> = match depth {
            1 => planes
                .iter()
                .map(|plane| {
                    let mut out = Vec::with_capacity(width as usize * height as usize);
                    for row in plane.chunks_exact(row_len) {
                        // Bitmap: 1 is black.
                        out.extend((0..width as usize).map(|x| {
                            if row[x / 8] >> (7 - x % 8) & 1 == 1 {
                                0
                            } else {
                                255
                            }
                        }));
                    }
                    out
                })
                .collect(),
            16 => planes
                .iter()
                .map(|plane| {
                    plane
                        .chunks_exact(2)
                        .map(|pair| {
                            ((u32::from(u16::from_be_bytes([pair[0], pair[1]])) + 128) / 257) as u8
                        })
                        .collect()
                })
                .collect(),
            _ => planes,
        };

        let pixels = width as usize * height as usize;
        let interleave = |planes: &[Vec<u8>]| -> Vec<u8> {
            let mut data = Vec::with_capacity(pixels * planes.len());
            for i in 0..pixels {
                data.extend(planes.iter().map(|plane| plane[i]));
            }
            data
        };
        let (format, data) = match (mode, alpha) {
            (INDEXED, _) => {
                if colour_data.len() < 768 {
                    return Err(Error::Corrupt("psd: indexed image without a palette"));
                }
                let transparent = resource(resources, 1047)
                    .and_then(|data| data.get(..2))
                    .map(|index| usize::from(u16::from_be_bytes([index[0], index[1]])));
                let entry = |i: usize| [colour_data[i], colour_data[256 + i], colour_data[512 + i]];
                match transparent {
                    Some(t) if t < 256 => (
                        PixelFormat::Rgba8,
                        samples[0]
                            .iter()
                            .flat_map(|&i| {
                                let [r, g, b] = entry(usize::from(i));
                                [r, g, b, if usize::from(i) == t { 0 } else { 255 }]
                            })
                            .collect(),
                    ),
                    _ => (
                        PixelFormat::Rgb8,
                        samples[0]
                            .iter()
                            .flat_map(|&i| entry(usize::from(i)))
                            .collect(),
                    ),
                }
            }
            (RGB, false) => (PixelFormat::Rgb8, interleave(&samples)),
            (RGB, true) => (PixelFormat::Rgba8, interleave(&samples)),
            (_, false) => (
                PixelFormat::Gray8,
                samples.into_iter().next().expect("one plane"),
            ),
            (_, true) => (PixelFormat::GrayAlpha8, interleave(&samples)),
        };

        let mut image = Image::new(ImageBuffer::new(width, height, format, data)?);
        image.meta = metadata(resources);
        Ok(Object::Image(image))
    }
}

/// Whether the layer info's count is negative: the specification's sign that
/// the first extra channel is the composite's transparency.
fn negative_layer_count(layers: &[u8], psb: bool) -> bool {
    let skip = if psb { 8 } else { 4 };
    layers
        .get(skip..skip + 2)
        .is_some_and(|count| i16::from_be_bytes([count[0], count[1]]) < 0)
}

/// The data of image resource `id`, if present and well formed.
fn resource(mut resources: &[u8], id: u16) -> Option<&[u8]> {
    while resources.len() >= 12 {
        let this = u16::from_be_bytes([resources[4], resources[5]]);
        // A Pascal name, padded so that it and its length byte take an even count.
        let name = (usize::from(resources[6]) + 2) & !1;
        let at = 6 + name;
        let len = resources.get(at..at + 4)?;
        let len = u32::from_be_bytes([len[0], len[1], len[2], len[3]]) as usize;
        let data = resources.get(at + 4..at + 4 + len)?;
        if this == id {
            return Some(data);
        }
        resources = resources.get(at + 4 + ((len + 1) & !1)..)?;
    }
    None
}

/// ICC (1039), EXIF (1058) and resolution (1005). Malformed resources read as
/// absent; metadata never fails a decode.
fn metadata(resources: &[u8]) -> Metadata {
    let mut meta = Metadata::default();
    meta.icc = resource(resources, 1039).map(<[u8]>::to_vec);
    meta.exif = resource(resources, 1058)
        .map(|data| data.strip_prefix(b"Exif\0\0").unwrap_or(data))
        .filter(|data| data.starts_with(b"II*\0") || data.starts_with(b"MM\0*"))
        .map(<[u8]>::to_vec);
    meta.orientation = meta.exif.as_deref().and_then(exif::orientation);
    // ResolutionInfo: fixed-point 16.16 pixels per inch, whatever unit the
    // document displays.
    meta.dpi = resource(resources, 1005).and_then(|info| {
        let fixed = |at: usize| {
            Some(u32::from_be_bytes(info.get(at..at + 4)?.try_into().ok()?) as f32 / 65536.0)
        };
        let (h, v) = (fixed(0)?, fixed(8)?);
        (h > 0.0 && v > 0.0).then_some((h, v))
    });
    meta
}
