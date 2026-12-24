//! The step between decode and encode: EXIF orientation.

use crate::{exif, Canvas, Dispose, Error, Frame, Image, ImageBuffer, Result, Sequence};

/// Turns `image` upright per `meta.orientation`: 1 identity, 2 flip
/// horizontal, 3 rotate 180, 4 flip vertical, 5 transpose, 6 rotate 90
/// clockwise, 7 transverse, 8 rotate 90 counter-clockwise; 5..=8 swap width
/// and height. `None` or a value outside 1..=8 is identity.
///
/// Afterwards `meta.orientation` is `Some(1)` and the Orientation inside
/// `meta.exif`, if there is one, is 1, so the image is never rotated twice.
/// An animation turns whole, and each page by its own orientation.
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
        let turned = orient(buffer, orientation);
        if let Some(Sequence::Animation(animation)) = &image.sequence {
            let (w, h) = (buffer.width, buffer.height);
            animation.check(w, h)?;
            let mut canvas = Canvas::unlimited(turned.width, turned.height);
            let first = Frame {
                x: 0,
                y: 0,
                delay: animation.delay,
                buffer: turned,
            };
            canvas.draw(first, false, Dispose::Keep)?;
            for frame in &animation.frames {
                let (x, y, buffer) = (frame.x, frame.y, &frame.buffer);
                let (from_right, from_bottom) = (w - x - buffer.width, h - y - buffer.height);
                let (x, y) = match orientation {
                    2 => (from_right, y),
                    3 => (from_right, from_bottom),
                    4 => (x, from_bottom),
                    5 => (y, x),
                    6 => (from_bottom, x),
                    7 => (from_bottom, from_right),
                    _ => (y, from_right),
                };
                let frame = Frame {
                    x,
                    y,
                    delay: frame.delay,
                    buffer: orient(buffer, orientation),
                };
                canvas.draw(frame, false, Dispose::Keep)?;
            }
            let turned = canvas.finish(animation.plays)?;
            (image.buffer, image.sequence) = (turned.buffer, turned.sequence);
        } else {
            image.buffer = turned;
        }
    }
    if let Some(Sequence::Pages(pages)) =
        image.sequence.take_if(|s| matches!(s, Sequence::Pages(_)))
    {
        let pages = pages.into_iter().map(apply_orientation);
        image.sequence = Some(Sequence::Pages(pages.collect::<Result<_>>()?));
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

    /// What an animation shows after each change, in `Rgba8`.
    fn shown(image: &Image) -> Vec<ImageBuffer> {
        let Some(Sequence::Animation(animation)) = &image.sequence else {
            panic!("no animation");
        };
        let mut canvas = image.buffer.clone();
        let mut shown = vec![canvas.clone()];
        for Frame { x, y, buffer, .. } in &animation.frames {
            for (i, row) in buffer
                .data
                .chunks_exact(buffer.width as usize * 4)
                .enumerate()
            {
                let at = ((*y as usize + i) * canvas.width as usize + *x as usize) * 4;
                canvas.data[at..at + row.len()].copy_from_slice(row);
            }
            shown.push(canvas.clone());
        }
        shown
    }

    #[test]
    fn an_animation_turns_whole() {
        let (w, h) = (5, 3);
        let pixels = |seed: u32, count: u32| -> Vec<u8> {
            (0..count)
                .flat_map(|i| [(seed + i) as u8, 0, 0, 255])
                .collect()
        };
        let mut canvas = Canvas::new(w, h, &crate::Limits::default()).unwrap();
        for (seed, (x, y, width, height)) in [(0, 0, w, h), (2, 1, 2, 2), (1, 0, 4, 1)]
            .into_iter()
            .enumerate()
        {
            let data = pixels(seed as u32 * 50, width * height);
            let frame = Frame {
                x,
                y,
                delay: 10 * seed as u32,
                buffer: ImageBuffer::rgba8(width, height, data).unwrap(),
            };
            canvas.draw(frame, false, Dispose::Keep).unwrap();
        }
        let image = canvas.finish(7).unwrap();
        for orientation in 1..=8 {
            let mut turned = image.clone();
            turned.meta.orientation = Some(orientation);
            let turned = apply_orientation(turned).unwrap();
            let expected: Vec<_> = shown(&image)
                .iter()
                .map(|buffer| match orientation {
                    1 => buffer.clone(),
                    _ => orient(buffer, orientation),
                })
                .collect();
            assert_eq!(shown(&turned), expected, "orientation {orientation}");
            let Some(Sequence::Animation(animation)) = &turned.sequence else {
                unreachable!();
            };
            animation
                .check(turned.buffer.width, turned.buffer.height)
                .unwrap();
            assert_eq!((animation.plays, animation.frames[1].delay), (7, 20));
        }
    }

    #[test]
    fn each_page_turns_by_its_own_orientation() {
        let mut page = source(PixelFormat::Rgb8);
        page.meta.orientation = Some(6);
        let mut image = source(PixelFormat::Gray8);
        image.sequence = Some(Sequence::Pages(vec![
            page.clone(),
            source(PixelFormat::Rgb8),
        ]));
        let turned = apply_orientation(image).unwrap();
        assert_eq!((turned.buffer.width, turned.buffer.height), (3, 2));
        let Some(Sequence::Pages(pages)) = turned.sequence else {
            panic!("no pages");
        };
        assert_eq!(pages[0], apply_orientation(page).unwrap());
        assert_eq!((pages[0].buffer.width, pages[1].buffer.width), (2, 3));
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
