//! What a shape is filled with: a colour, a gradient or a picture.

use crate::geometry::{p, Transform, P};
use crate::raster::Premultiplied;
use crate::values::Color;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Spread {
    Pad,
    Reflect,
    Repeat,
}

#[derive(Debug)]
pub(crate) enum Line {
    /// Along `along` from `from`, scaled so that a dot product is the offset.
    Linear { from: P, along: P },
    /// From the circle around `focus` to the one around `center`.
    Radial {
        focus: P,
        inner: f64,
        center: P,
        outer: f64,
    },
}

#[derive(Debug)]
pub(crate) struct Gradient {
    /// Offsets that never go down, and the colours there.
    pub(crate) stops: Vec<(f64, Color)>,
    pub(crate) line: Line,
    pub(crate) spread: Spread,
    /// From the image's pixels to the gradient's coordinates.
    pub(crate) inverse: Transform,
    pub(crate) opacity: f64,
}

pub(crate) struct Picture {
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// RGBA, not premultiplied.
    pub(crate) data: Vec<u8>,
    /// From the image's pixels to the picture's.
    pub(crate) inverse: Transform,
    pub(crate) opacity: f64,
}

pub(crate) enum Shader {
    Solid(Premultiplied),
    Gradient(Gradient),
    Picture(Picture),
}

pub(crate) fn premultiply([r, g, b, a]: Color, opacity: f64) -> Premultiplied {
    let a = a * opacity as f32;
    [r * a, g * a, b * a, a]
}

impl Shader {
    /// The colour at the middle of a pixel.
    pub(crate) fn at(&self, x: usize, y: usize) -> Premultiplied {
        let at = p(x as f64 + 0.5, y as f64 + 0.5);
        match self {
            Shader::Solid(color) => *color,
            Shader::Gradient(gradient) => gradient.at(at),
            Shader::Picture(picture) => picture.at(at),
        }
    }
}

impl Gradient {
    fn at(&self, at: P) -> Premultiplied {
        let at = self.inverse.apply(at);
        let Some(offset) = self.line.offset(at) else {
            return [0.0; 4];
        };
        let offset = match self.spread {
            Spread::Pad => offset.clamp(0.0, 1.0),
            Spread::Repeat => offset.rem_euclid(1.0),
            Spread::Reflect => 1.0 - (offset.rem_euclid(2.0) - 1.0).abs(),
        };
        let after = self.stops.partition_point(|&(stop, _)| stop <= offset);
        let color = match (after.checked_sub(1), self.stops.get(after)) {
            (None, _) => self.stops[0].1,
            (Some(last), None) => self.stops[last].1,
            (Some(before), Some(&(end, to))) => {
                let (start, from) = self.stops[before];
                let part = ((offset - start) / (end - start)) as f32;
                std::array::from_fn(|i| from[i] + (to[i] - from[i]) * part)
            }
        };
        premultiply(color, self.opacity)
    }
}

impl Line {
    fn offset(&self, at: P) -> Option<f64> {
        match *self {
            Line::Linear { from, along } => Some((at - from).dot(along)),
            Line::Radial {
                focus,
                inner,
                center,
                outer,
            } => {
                // The largest t whose circle, between the two, goes through `at`
                // and has a radius that is not negative.
                let (to, wide, at) = (center - focus, outer - inner, at - focus);
                let a = to.dot(to) - wide * wide;
                let b = at.dot(to) + inner * wide;
                let c = at.dot(at) - inner * inner;
                let fits = |t: f64| (inner + t * wide >= 0.0).then_some(t);
                if a.abs() < 1e-12 {
                    return if b == 0.0 { None } else { fits(c / (2.0 * b)) };
                }
                let root = (b * b - a * c).max(-1.0);
                if root < 0.0 {
                    return None;
                }
                let (one, two) = ((b + root.sqrt()) / a, (b - root.sqrt()) / a);
                fits(one.max(two)).or_else(|| fits(one.min(two)))
            }
        }
    }
}

impl Picture {
    /// How many of the picture's pixels one of the image's covers, each way.
    pub(crate) fn footprint(&self) -> P {
        let [a, b, c, d, ..] = self.inverse.0;
        p((a.abs() + c.abs()).max(1.0), (b.abs() + d.abs()).max(1.0))
    }

    /// The mean of what the pixel covers, at least a pixel's worth of it: that
    /// blends neighbours when the picture is enlarged.
    fn at(&self, at: P) -> Premultiplied {
        let at = self.inverse.apply(at);
        let size = self.footprint();
        let columns = weights(at.x, size.x, self.width);
        let mut sum = [0.0; 4];
        for (y, down) in weights(at.y, size.y, self.height) {
            for (x, across) in columns.clone() {
                let start = (y * self.width + x) * 4;
                let pixel = &self.data[start..start + 4];
                let weight = (down * across) as f32;
                let alpha = f32::from(pixel[3]) / 255.0 * weight;
                for (sum, &c) in sum.iter_mut().zip(&pixel[..3]) {
                    *sum += f32::from(c) / 255.0 * alpha;
                }
                sum[3] += alpha;
            }
        }
        sum.map(|c| c * self.opacity as f32)
    }
}

/// The pixels of `0..whole` that a span of `size` around `middle` covers, and
/// how much of the span each is. The ones at the borders go on forever.
fn weights(middle: f64, size: f64, whole: usize) -> impl Iterator<Item = (usize, f64)> + Clone {
    let last = whole as f64 - 1.0;
    let start = (middle - size / 2.0).clamp(-size, last + 1.0);
    let end = start + size;
    (start.floor() as i64..end.ceil() as i64).map(move |at| {
        let covered = (at as f64 + 1.0).min(end) - (at as f64).max(start);
        ((at.max(0) as usize).min(whole - 1), covered / size)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radial_offsets() {
        let line = Line::Radial {
            focus: p(0.0, 0.0),
            inner: 0.0,
            center: p(0.0, 0.0),
            outer: 10.0,
        };
        assert_eq!(line.offset(p(3.0, 4.0)), Some(0.5));
        let off_center = Line::Radial {
            focus: p(5.0, 0.0),
            inner: 0.0,
            center: p(0.0, 0.0),
            outer: 10.0,
        };
        assert_eq!(off_center.offset(p(10.0, 0.0)), Some(1.0));
        assert_eq!(off_center.offset(p(-10.0, 0.0)), Some(1.0));
        assert_eq!(off_center.offset(p(5.0, 0.0)), Some(0.0));
    }

    #[test]
    fn a_picture_blends_when_enlarged_and_averages_when_reduced() {
        let picture = |scale: f64| Picture {
            width: 2,
            height: 1,
            data: vec![0, 0, 0, 255, 255, 255, 255, 255],
            inverse: Transform::scale(scale, scale),
            opacity: 1.0,
        };
        let red = |scale: f64, x: f64| (picture(scale).at(p(x, 0.5))[0] * 100.0).round();
        assert_eq!(
            [0.5, 1.5, 2.5, 3.5].map(|x| red(0.5, x)),
            [0.0, 25.0, 75.0, 100.0]
        );
        assert_eq!(red(2.0, 0.5), 50.0);
        assert_eq!(picture(2.0).at(p(0.5, 0.5))[3], 1.0);
    }
}
