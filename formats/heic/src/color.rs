//! From luma and chroma to pixels.

use primateria_core::{Error, ImageBuffer, PixelFormat, Result};

use crate::hevc::{Colour, Plane};

/// How much of red and of blue is in luma, by the matrix coefficients of
/// ISO/IEC 23091-2.
fn weights(matrix: u16) -> Result<(f32, f32)> {
    Ok(match matrix {
        1 => (0.2126, 0.0722),
        // Where nothing is said it is this one, as for JPEG.
        2 | 5 | 6 => (0.299, 0.114),
        4 => (0.3, 0.11),
        7 => (0.212, 0.087),
        9 => (0.2627, 0.0593),
        _ => return Err(Error::UnsupportedFeature("heic: this colour matrix")),
    })
}

/// The lowest value of luma, and what brings luma and chroma to 0..=255.
fn scales(colour: &Colour, depth: u32) -> (f32, f32, f32) {
    let unit = (1u32 << (depth - 8)) as f32;
    match colour.full_range {
        true => {
            let scale = 255.0 / ((1u32 << depth) - 1) as f32;
            (0.0, scale, scale)
        }
        false => (16.0 * unit, 255.0 / (219.0 * unit), 255.0 / (224.0 * unit)),
    }
}

/// The nearest byte.
fn byte(value: f32) -> u8 {
    (value + 0.5) as u8
}

/// The two samples of chroma around a sample of luma, the first counted from
/// 1, and the weight of the second in quarters. `late` is how far the first
/// sample of chroma is from the first of luma, in halves of a sample.
fn around(place: usize, late: usize) -> (usize, usize) {
    let quarters = 4 + 2 * place - late;
    (quarters / 4, quarters % 4)
}

/// The pixels of a picture: grey if it has no chroma, else RGB, with alpha if
/// there is a plane of it, which is as large as luma.
pub(crate) fn pixels(
    planes: &[Plane],
    colour: &Colour,
    alpha: Option<&Plane>,
) -> Result<ImageBuffer> {
    let luma = &planes[0];
    let format = match (planes.len() > 1, alpha.is_some()) {
        (true, true) => PixelFormat::Rgba8,
        (true, false) => PixelFormat::Rgb8,
        (false, true) => PixelFormat::GrayAlpha8,
        (false, false) => PixelFormat::Gray8,
    };
    let per_pixel = format.bytes_per_pixel();
    let mut data = vec![0; luma.width * luma.height * per_pixel];
    let rows = data.chunks_exact_mut(luma.width * per_pixel);
    if let [luma, chroma @ ..] = planes {
        if let [cb, cr] = chroma {
            rgb(luma, [cb, cr], colour, per_pixel, rows)?;
        } else {
            let (low, scale, _) = scales(colour, luma.depth);
            for (y, row) in rows.enumerate() {
                for (pixel, value) in row.chunks_exact_mut(per_pixel).zip(luma.row(y)) {
                    pixel[0] = byte((f32::from(*value) - low) * scale);
                }
            }
        }
    }
    if let Some(alpha) = alpha {
        let scale = 255.0 / ((1u32 << alpha.depth) - 1) as f32;
        for (pixel, value) in data.chunks_exact_mut(per_pixel).zip(&alpha.samples) {
            pixel[per_pixel - 1] = byte(f32::from(*value) * scale);
        }
    }
    ImageBuffer::new(luma.width as u32, luma.height as u32, format, data)
}

fn rgb<'a>(
    luma: &Plane,
    chroma: [&Plane; 2],
    colour: &Colour,
    per_pixel: usize,
    rows: impl Iterator<Item = &'a mut [u8]>,
) -> Result<()> {
    let (red, blue) = weights(colour.matrix)?;
    let green = 1.0 - red - blue;
    let (low, luma_scale, _) = scales(colour, luma.depth);
    let (_, _, chroma_scale) = scales(colour, chroma[0].depth);
    // Chroma is interpolated in sixteenths.
    let middle = (16u32 << (chroma[0].depth - 1)) as f32;
    let chroma_scale = chroma_scale / 16.0;
    let red_of_cr = 2.0 * (1.0 - red) * chroma_scale;
    let blue_of_cb = 2.0 * (1.0 - blue) * chroma_scale;
    let green_of_cb = blue_of_cb * blue / green;
    let green_of_cr = red_of_cr * red / green;

    let late_across = (colour.chroma_at % 2) as usize;
    let late_down = [1, 0, 2][colour.chroma_at as usize / 2 % 3];
    let mut lines = [(); 2].map(|()| vec![0.0f32; luma.width]);
    let mut mixed = vec![0u32; chroma[0].width + 2];
    for (y, row) in rows.enumerate() {
        let (first, weight) = around(y, late_down);
        for (plane, line) in chroma.iter().zip(&mut lines) {
            // The outermost samples are repeated on each side.
            let last = plane.height - 1;
            let above = plane.row(first.saturating_sub(1).min(last));
            let below = plane.row(first.min(last));
            let weight = weight as u32;
            for ((mixed, above), below) in mixed[1..].iter_mut().zip(above).zip(below) {
                *mixed = u32::from(*above) * (4 - weight) + u32::from(*below) * weight;
            }
            mixed[0] = mixed[1];
            mixed[plane.width + 1] = mixed[plane.width];
            for (x, value) in line.iter_mut().enumerate() {
                let (first, weight) = around(x, late_across);
                let weight = weight as u32;
                *value = (mixed[first] * (4 - weight) + mixed[first + 1] * weight) as f32 - middle;
            }
        }
        let [cb, cr] = &lines;
        let pixels = row.chunks_exact_mut(per_pixel).zip(luma.row(y));
        for ((pixel, luma), (cb, cr)) in pixels.zip(cb.iter().zip(cr)) {
            let luma = (f32::from(*luma) - low) * luma_scale;
            pixel[0] = byte(luma + red_of_cr * cr);
            pixel[1] = byte(luma - green_of_cb * cb - green_of_cr * cr);
            pixel[2] = byte(luma + blue_of_cb * cb);
        }
    }
    Ok(())
}
