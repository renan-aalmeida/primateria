//! PSD encoder: version 1, 8-bit, PackBits.

use primateria_core::{EncodeOptions, Encoder, Error, Image, Object, PixelFormat, Result};

use crate::{packbits, SIGNATURE};

/// Writes `Gray8` as one grayscale channel, opaque images as RGB and images
/// with any alpha below 255 as RGB plus alpha with one layer (see the crate
/// docs). The ICC profile goes into resource 1039 when it is RGB (or grey,
/// for grey pixels), EXIF into 1058, DPI into 1005.
#[derive(Debug, Default, Clone, Copy)]
pub struct PsdEncoder;

impl Encoder for PsdEncoder {
    /// `ClassMismatch` for a non-image `Object`; `Corrupt("dimensions:
    /// zero")`; `LimitExceeded("psd: dimension")` above 30000, PSD's limit;
    /// `Corrupt("image buffer: size mismatch")` from `to_format`.
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        let image = obj.image()?;
        let buffer = &image.buffer;
        if buffer.width == 0 || buffer.height == 0 {
            return Err(Error::Corrupt("dimensions: zero"));
        }
        if buffer.width > 30_000 || buffer.height > 30_000 {
            return Err(Error::LimitExceeded("psd: dimension"));
        }
        let (width, height) = (buffer.width as usize, buffer.height as usize);

        let gray = buffer.format == PixelFormat::Gray8;
        let planes: Vec<Vec<u8>> = if gray {
            vec![buffer.data.clone()]
        } else {
            let rgba = buffer.to_format(PixelFormat::Rgba8)?;
            let opaque = rgba.data.chunks_exact(4).all(|p| p[3] == 255);
            let count = if opaque { 3 } else { 4 };
            (0..count)
                .map(|c| rgba.data.chunks_exact(4).map(|p| p[c]).collect())
                .collect()
        };
        let alpha = planes.len() == 4;

        let mut out = Vec::new();
        out.extend_from_slice(SIGNATURE);
        out.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&(planes.len() as u16).to_be_bytes());
        out.extend_from_slice(&(height as u32).to_be_bytes());
        out.extend_from_slice(&(width as u32).to_be_bytes());
        out.extend_from_slice(&8u16.to_be_bytes());
        out.extend_from_slice(&(if gray { 1u16 } else { 3 }).to_be_bytes());
        out.extend_from_slice(&[0; 4]); // colour mode data

        let resources = resources(image, gray);
        out.extend_from_slice(&(resources.len() as u32).to_be_bytes());
        out.extend_from_slice(&resources);

        if alpha {
            // One layer, channels alpha (-1), red, green, blue.
            let order = [3, 0, 1, 2];
            let channel_data: Vec<Vec<u8>> = order
                .iter()
                .map(|&c| {
                    let mut data = 1u16.to_be_bytes().to_vec();
                    data.extend(packed(&planes[c..c + 1], width, height));
                    data
                })
                .collect();
            let mut info = (-1i16).to_be_bytes().to_vec();
            info.extend_from_slice(&[0; 8]); // top, left
            info.extend_from_slice(&(height as u32).to_be_bytes());
            info.extend_from_slice(&(width as u32).to_be_bytes());
            info.extend_from_slice(&4u16.to_be_bytes());
            for (id, data) in [-1i16, 0, 1, 2].iter().zip(&channel_data) {
                info.extend_from_slice(&id.to_be_bytes());
                info.extend_from_slice(&(data.len() as u32).to_be_bytes());
            }
            info.extend_from_slice(b"8BIMnorm");
            info.extend_from_slice(&[255, 0, 0, 0]); // opacity, clipping, flags, filler
            info.extend_from_slice(&12u32.to_be_bytes());
            info.extend_from_slice(&[0; 12]); // mask, blending ranges, empty name
            for data in &channel_data {
                info.extend_from_slice(data);
            }
            if info.len() % 2 == 1 {
                info.push(0);
            }
            let total = 4 + info.len() + 4;
            out.extend_from_slice(&(total as u32).to_be_bytes());
            out.extend_from_slice(&(info.len() as u32).to_be_bytes());
            out.extend_from_slice(&info);
            out.extend_from_slice(&[0; 4]); // global layer mask
        } else {
            out.extend_from_slice(&[0; 4]);
        }

        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend(packed(&planes, width, height));
        Ok(out)
    }
}

/// Every row of every plane PackBits-compressed: the row byte counts (2 bytes
/// each, plane by plane), then the rows.
fn packed(planes: &[Vec<u8>], width: usize, height: usize) -> Vec<u8> {
    let mut counts = Vec::with_capacity(planes.len() * height * 2);
    let mut rows = Vec::new();
    for plane in planes {
        for row in plane.chunks_exact(width) {
            let before = rows.len();
            packbits::pack(row, &mut rows);
            // At most width + width / 128 + 1 bytes, under 30 300.
            counts.extend_from_slice(&((rows.len() - before) as u16).to_be_bytes());
        }
    }
    counts.extend(rows);
    counts
}

/// Image resources: resolution, ICC profile and EXIF, each as an `8BIM`
/// block with an empty name.
fn resources(image: &Image, gray: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut block = |id: u16, data: &[u8]| {
        out.extend_from_slice(b"8BIM");
        out.extend_from_slice(&id.to_be_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
    };
    if let Some((h, v)) = image.meta.dpi {
        let fixed = |dpi: f32| ((dpi.clamp(0.0, 32767.0) * 65536.0).round() as u32).to_be_bytes();
        let mut info = Vec::with_capacity(16);
        for dpi in [h, v] {
            info.extend_from_slice(&fixed(dpi));
            info.extend_from_slice(&[0, 1, 0, 1]); // shown in pixels per inch, inches
        }
        block(1005, &info);
    }
    let wanted: &[u8; 4] = if gray { b"GRAY" } else { b"RGB " };
    if let Some(icc) = &image.meta.icc {
        if image.meta.icc_colour_space().as_ref() == Some(wanted) {
            block(1039, icc);
        }
    }
    if let Some(exif) = &image.meta.exif {
        block(1058, exif);
    }
    out
}
