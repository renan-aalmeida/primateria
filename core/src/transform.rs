//! The step between decode and encode: EXIF orientation.

use crate::{exif, Error, Image, ImageBuffer, Result};

/// Turns `image` upright per `meta.orientation`: 1 identity, 2 flip
/// horizontal, 3 rotate 180, 4 flip vertical, 5 transpose, 6 rotate 90
/// clockwise, 7 transverse, 8 rotate 90 counter-clockwise; 5..=8 swap width
/// and height. `None` or a value outside 1..=8 is identity.
///
/// Afterwards `meta.orientation` is `Some(1)` and the Orientation inside
/// `meta.exif`, if there is one, is 1, so the image is never rotated twice.
///
/// `Corrupt("image buffer: size mismatch")` unless `data.len()` matches the
/// dimensions and format.
pub fn apply_orientation(mut image: Image) -> Result<Image> {
    let buffer = &image.buffer;
    let len = ImageBuffer::expected_len(buffer.width, buffer.height, buffer.format);
    if len != Some(buffer.data.len()) {
        return Err(Error::Corrupt("image buffer: size mismatch"));
    }
    let orientation = image.meta.orientation.unwrap_or(1);
    if (2..=8).contains(&orientation) {
        image.buffer = orient(buffer, orientation);
    }
    image.meta.orientation = Some(1);
    if let Some(exif) = image.meta.exif.as_mut() {
        exif::reset_orientation(exif);
    }
    Ok(image)
}

/// `buffer` with orientation 2..=8 applied; its length is already checked.
fn orient(buffer: &ImageBuffer, orientation: u8) -> ImageBuffer {
    let (w, h) = (buffer.width as usize, buffer.height as usize);
    let (width, height) = if orientation >= 5 {
        (buffer.height, buffer.width)
    } else {
        (buffer.width, buffer.height)
    };
    let bpp = buffer.format.bytes_per_pixel();
    let mut data = Vec::with_capacity(buffer.data.len());
    for y in 0..height as usize {
        for x in 0..width as usize {
            // Source pixel of output pixel (x, y); every term stays in range.
            let (sx, sy) = match orientation {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            let at = (sy * w + sx) * bpp;
            data.extend_from_slice(&buffer.data[at..at + bpp]);
        }
    }
    ImageBuffer {
        width,
        height,
        format: buffer.format,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PixelFormat;

    /// 3x2 with distinct bytes: pixel `i` (row-major) is `[16 i, 16 i + 1, ..]`.
    fn source(format: PixelFormat) -> Image {
        let bpp = format.bytes_per_pixel();
        let data = (0..6 * bpp)
            .map(|b| (b / bpp * 16 + b % bpp) as u8)
            .collect();
        Image::new(ImageBuffer::new(3, 2, format, data).unwrap())
    }

    /// Source pixel indices of the output, row-major, for
    /// ```text
    /// 0 1 2
    /// 3 4 5
    /// ```
    const EXPECTED: [(u32, u32, [usize; 6]); 8] = [
        (3, 2, [0, 1, 2, 3, 4, 5]),
        (3, 2, [2, 1, 0, 5, 4, 3]),
        (3, 2, [5, 4, 3, 2, 1, 0]),
        (3, 2, [3, 4, 5, 0, 1, 2]),
        (2, 3, [0, 3, 1, 4, 2, 5]),
        (2, 3, [3, 0, 4, 1, 5, 2]),
        (2, 3, [5, 2, 4, 1, 3, 0]),
        (2, 3, [2, 5, 1, 4, 0, 3]),
    ];

    #[test]
    fn maps_all_eight_orientations_for_every_format() {
        use PixelFormat::{Gray8, GrayAlpha8, Rgb8, Rgba8};
        for format in [Rgba8, Rgb8, Gray8, GrayAlpha8] {
            let bpp = format.bytes_per_pixel();
            let pixels = source(format).buffer.data;
            for (orientation, (width, height, order)) in (1..=8).zip(EXPECTED) {
                let mut image = source(format);
                image.meta.orientation = Some(orientation);
                let out = apply_orientation(image).unwrap();
                let data: Vec<u8> = order
                    .iter()
                    .flat_map(|&i| pixels[i * bpp..(i + 1) * bpp].to_vec())
                    .collect();
                assert_eq!(
                    out.buffer,
                    ImageBuffer::new(width, height, format, data).unwrap(),
                    "{format:?}, orientation {orientation}"
                );
                assert_eq!(out.meta.orientation, Some(1));
            }
        }
    }

    #[test]
    fn missing_or_out_of_range_orientation_is_identity() {
        for orientation in [None, Some(0), Some(9)] {
            let mut image = source(PixelFormat::Rgba8);
            image.meta.orientation = orientation;
            let out = apply_orientation(image).unwrap();
            assert_eq!(out.buffer, source(PixelFormat::Rgba8).buffer);
            assert_eq!(out.meta.orientation, Some(1));
        }
    }

    #[test]
    fn resets_the_orientation_inside_exif() {
        // IFD0 at 8 with one entry: Orientation, SHORT, count 1, value 6.
        let exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
        assert_eq!(exif::orientation(&exif), Some(6));
        let mut image = source(PixelFormat::Gray8);
        image.meta.orientation = Some(6);
        image.meta.exif = Some(exif);
        let out = apply_orientation(image).unwrap();
        assert_eq!((out.buffer.width, out.buffer.height), (2, 3));
        assert_eq!(
            exif::orientation(out.meta.exif.as_deref().unwrap()),
            Some(1)
        );
    }

    #[test]
    fn size_mismatch_is_corrupt() {
        let mut image = source(PixelFormat::Rgb8);
        image.buffer.data.pop();
        image.meta.orientation = Some(6);
        assert!(matches!(
            apply_orientation(image),
            Err(Error::Corrupt("image buffer: size mismatch"))
        ));
    }
}
