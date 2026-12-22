//! How much of each pixel a shape covers, and pixels to blend it into.

use crate::geometry::{p, P};

/// Pixels from `x0`, `y0` up to `x1`, `y1`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Area {
    pub(crate) x0: usize,
    pub(crate) y0: usize,
    pub(crate) x1: usize,
    pub(crate) y1: usize,
}

impl Area {
    pub(crate) fn width(&self) -> usize {
        self.x1.saturating_sub(self.x0)
    }

    pub(crate) fn height(&self) -> usize {
        self.y1.saturating_sub(self.y0)
    }

    pub(crate) fn pixels(&self) -> usize {
        self.width() * self.height()
    }

    /// What both have; no rows at all when that is nothing.
    pub(crate) fn intersect(&self, o: &Area) -> Area {
        let both = Area {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        };
        if both.pixels() == 0 {
            return Area::default();
        }
        both
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) enum Rule {
    #[default]
    NonZero,
    EvenOdd,
}

/// Sums the signed area to the right of each edge, pixel by pixel, so that the
/// sum along a row is how many times the shape winds around each pixel, exact
/// for the part of it that an edge crosses.
pub(crate) struct Raster {
    area: Area,
    sums: Vec<f32>,
    /// The columns of each row that edges touch.
    touched: Vec<(usize, usize)>,
    row: Vec<f32>,
    /// What drawing has cost so far, about a pixel each. Past `most`, edges are
    /// left out: the image is an error by then.
    pub(crate) work: u64,
    pub(crate) most: u64,
}

impl Raster {
    pub(crate) fn new(most: u64) -> Raster {
        Raster {
            area: Area::default(),
            sums: Vec::new(),
            touched: Vec::new(),
            row: Vec::new(),
            work: 0,
            most,
        }
    }

    /// How much `polygons` cover each pixel of `area`: `row(y, x, coverage)` for
    /// each row they are in, with the pixels from `x` on, from 0 to 1.
    pub(crate) fn cover(
        &mut self,
        polygons: &[Vec<P>],
        rule: Rule,
        area: Area,
        mut row: impl FnMut(usize, usize, &[f32]),
    ) {
        if area.pixels() == 0 {
            return;
        }
        // A band at a time, so that a large image needs little more memory.
        let band = ((1 << 20) / area.width()).max(1);
        for y0 in (area.y0..area.y1).step_by(band) {
            let y1 = (y0 + band).min(area.y1);
            self.start(Area { y0, y1, ..area });
            for polygon in polygons {
                self.polygon(polygon);
            }
            self.finish(rule, &mut row);
        }
    }

    fn start(&mut self, area: Area) {
        self.area = area;
        let (width, height) = (area.width() + 2, area.height());
        if self.sums.len() < width * height {
            self.sums.resize(width * height, 0.0);
        }
        self.touched.clear();
        self.touched.resize(height, (usize::MAX, 0));
        self.row.resize(width, 0.0);
        self.work += height as u64;
    }

    fn polygon(&mut self, points: &[P]) {
        for (from, to) in points.iter().zip(points.iter().cycle().skip(1)) {
            self.edge(*from, *to);
        }
    }

    fn edge(&mut self, from: P, to: P) {
        self.work += 1;
        if self.work > self.most {
            return;
        }
        let origin = p(self.area.x0 as f64, self.area.y0 as f64);
        let (from, to) = (from - origin, to - origin);
        if !(from.x + from.y + to.x + to.y).is_finite() || from.y == to.y {
            return;
        }
        let (mut a, mut b, down) = match from.y < to.y {
            true => (from, to, 1.0),
            false => (to, from, -1.0),
        };
        let (width, height) = (self.area.width() as f64, self.area.height() as f64);
        let slope = (b.x - a.x) / (b.y - a.y);
        if a.y < 0.0 {
            a = p(a.x - a.y * slope, 0.0);
        }
        if b.y > height {
            b = p(b.x + (height - b.y) * slope, height);
        }
        if a.y >= b.y {
            return;
        }
        // Left of the area an edge counts as one on its border; right of it, not
        // at all.
        let mut cuts = [a.y, b.y, b.y, b.y];
        let mut n = 1;
        let mut borders = [0.0, width].map(|x| a.y + (x - a.x) / slope);
        borders.sort_by(f64::total_cmp);
        for y in borders {
            if y > cuts[n - 1] && y < b.y {
                cuts[n] = y;
                n += 1;
            }
        }
        cuts[n] = b.y;
        for i in 0..n {
            let (y0, y1) = (cuts[i], cuts[i + 1]);
            let x = |y: f64| a.x + (y - a.y) * slope;
            let middle = x((y0 + y1) / 2.0);
            if middle < width {
                let inside = |x: f64| {
                    if middle <= 0.0 {
                        0.0
                    } else {
                        x.clamp(0.0, width)
                    }
                };
                self.piece(p(inside(x(y0)), y0), p(inside(x(y1)), y1), down);
            }
        }
    }

    /// An edge going down that lies in the area.
    fn piece(&mut self, a: P, b: P, down: f64) {
        let slope = (b.x - a.x) / (b.y - a.y);
        let stride = self.area.width() + 2;
        let right = self.area.width() as f64;
        let mut x = a.x;
        for row in a.y as usize..(b.y.ceil() as usize).min(self.area.height()) {
            let dy = (row as f64 + 1.0).min(b.y) - (row as f64).max(a.y);
            if dy <= 0.0 {
                continue;
            }
            let next = (x + slope * dy).clamp(0.0, right);
            let height = dy * down;
            let (x0, x1) = (x.min(next), x.max(next));
            let first = x0 as usize;
            let last = (x1.ceil() as usize).max(first + 1);
            let sums = &mut self.sums[row * stride..(row + 1) * stride];
            let mut add = |at: usize, value: f64| sums[at] += value as f32;
            if last == first + 1 {
                let right_of = (x0 + x1) / 2.0 - first as f64;
                add(first, height * (1.0 - right_of));
                add(first + 1, height * right_of);
            } else {
                // The covered part of each pixel from the first on, as a
                // difference from the one before.
                let per = 1.0 / (x1 - x0);
                let start = first as f64 + 1.0 - x0;
                let mut before = 0.0;
                for at in first..last {
                    let right_edge = at as f64 + 1.0;
                    let covered = if at == first {
                        0.5 * per * start * start
                    } else if right_edge >= x1 {
                        let rest = x1 - at as f64;
                        1.0 - 0.5 * per * rest * rest
                    } else {
                        per * (right_edge - 0.5 - x0)
                    };
                    add(at, height * (covered - before));
                    before = covered;
                }
                add(last, height * (1.0 - before));
            }
            let touched = &mut self.touched[row];
            *touched = (touched.0.min(first), touched.1.max(last));
            self.work += (last - first) as u64;
            x = next;
        }
    }

    fn finish(&mut self, rule: Rule, mut row: impl FnMut(usize, usize, &[f32])) {
        let (width, stride) = (self.area.width(), self.area.width() + 2);
        for (y, &(first, last)) in self.touched.iter().enumerate() {
            if first > last || first >= width {
                if first <= last {
                    self.sums[y * stride + first..=y * stride + last].fill(0.0);
                }
                continue;
            }
            let sums = &mut self.sums[y * stride + first..=y * stride + last];
            let mut sum = 0.0;
            let mut end = 0;
            let cover = |sum: f32| match rule {
                Rule::NonZero => sum.abs().min(1.0),
                Rule::EvenOdd => {
                    let turns = sum.abs() % 2.0;
                    turns.min(2.0 - turns)
                }
            };
            for value in sums {
                sum += *value;
                *value = 0.0;
                self.row[end] = cover(sum);
                end += 1;
            }
            let mut end = end.min(width - first);
            // The shape goes on past the right border.
            if cover(sum) > 1e-3 {
                self.row[end..width - first].fill(cover(sum));
                end = width - first;
            }
            self.work += end as u64;
            row(self.area.y0 + y, self.area.x0 + first, &self.row[..end]);
        }
    }
}

/// How much of each pixel of `area` shows, from 0 to 255.
#[derive(Debug, Clone)]
pub(crate) struct Mask {
    pub(crate) area: Area,
    pub(crate) data: Vec<u8>,
}

impl Mask {
    pub(crate) fn new(area: Area) -> Mask {
        Mask {
            area,
            data: vec![0; area.pixels()],
        }
    }

    /// The pixels of row `y` from column `x` on.
    pub(crate) fn row(&self, y: usize, x: usize) -> &[u8] {
        let start = (y - self.area.y0) * self.area.width();
        &self.data[start + x - self.area.x0..start + self.area.width()]
    }

    pub(crate) fn row_mut(&mut self, y: usize, x: usize) -> &mut [u8] {
        let start = (y - self.area.y0) * self.area.width();
        let width = self.area.width();
        &mut self.data[start + x - self.area.x0..start + width]
    }
}

/// A colour with its red, green and blue already multiplied by its alpha, each
/// from 0 to 1.
pub(crate) type Premultiplied = [f32; 4];

/// The pixels of `area`, red, green, blue and alpha, multiplied by the alpha.
pub(crate) struct Layer {
    pub(crate) area: Area,
    pub(crate) data: Vec<[u8; 4]>,
}

impl Layer {
    pub(crate) fn new(area: Area) -> Layer {
        Layer {
            area,
            data: vec![[0; 4]; area.pixels()],
        }
    }

    pub(crate) fn row_mut(&mut self, y: usize, x: usize) -> &mut [[u8; 4]] {
        let start = (y - self.area.y0) * self.area.width();
        let width = self.area.width();
        &mut self.data[start + x - self.area.x0..start + width]
    }

    /// Not premultiplied, as image files have it.
    pub(crate) fn into_rgba(mut self) -> Vec<u8> {
        for pixel in &mut self.data {
            let alpha = u32::from(pixel[3]);
            if alpha != 0 && alpha != 255 {
                for c in &mut pixel[..3] {
                    *c = ((u32::from(*c) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
        self.data.into_flattened()
    }
}

/// Puts `source`, `amount` (0 to 1) of it, over a pixel.
pub(crate) fn blend(pixel: &mut [u8; 4], source: Premultiplied, amount: f32) {
    let rest = 1.0 - source[3] * amount;
    for (out, source) in pixel.iter_mut().zip(source) {
        *out = (source * amount * 255.0 + f32::from(*out) * rest + 0.5) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coverage(polygons: &[&[(f64, f64)]], rule: Rule) -> Vec<Vec<u8>> {
        let area = Area {
            x0: 0,
            y0: 0,
            x1: 4,
            y1: 3,
        };
        let mut raster = Raster::new(1 << 20);
        // Twice: a shape leaves nothing behind for the next.
        let mut out = Vec::new();
        let polygons: Vec<Vec<P>> = polygons
            .iter()
            .map(|polygon| polygon.iter().map(|&(x, y)| p(x, y)).collect())
            .collect();
        for _ in 0..2 {
            out = vec![vec![0; 4]; 3];
            raster.cover(&polygons, rule, area, |y, x, row| {
                for (i, c) in row.iter().enumerate() {
                    out[y][x + i] = (c * 100.0).round() as u8;
                }
            });
        }
        out
    }

    #[test]
    fn coverage_is_the_exact_area() {
        let square: &[(f64, f64)] = &[(0.5, 0.0), (2.25, 0.0), (2.25, 1.5), (0.5, 1.5)];
        assert_eq!(
            coverage(&[square], Rule::NonZero),
            [[50, 100, 25, 0], [25, 50, 13, 0], [0, 0, 0, 0]]
        );
        let slope: &[(f64, f64)] = &[(0.0, 0.0), (4.0, 2.0), (0.0, 2.0)];
        assert_eq!(
            coverage(&[slope], Rule::NonZero),
            [[75, 25, 0, 0], [100, 100, 75, 25], [0, 0, 0, 0]]
        );
        let past_every_border: &[(f64, f64)] =
            &[(-9.0, -9.0), (99.0, -9.0), (99.0, 2.5), (-9.0, 2.5)];
        assert_eq!(
            coverage(&[past_every_border], Rule::NonZero),
            [[100; 4], [100; 4], [50; 4]]
        );
        let crossing: &[(f64, f64)] = &[(-2.0, 0.0), (6.0, 0.0), (2.0, 2.0)];
        assert_eq!(
            coverage(&[crossing], Rule::NonZero),
            [[100; 4], [25, 75, 75, 25], [0, 0, 0, 0]]
        );
    }

    #[test]
    fn overlaps_follow_the_rule() {
        let outer: &[(f64, f64)] = &[(0.0, 0.0), (4.0, 0.0), (4.0, 1.0), (0.0, 1.0)];
        let inner: &[(f64, f64)] = &[(1.0, 0.0), (2.5, 0.0), (2.5, 1.0), (1.0, 1.0)];
        assert_eq!(coverage(&[outer, inner], Rule::NonZero)[0], [100; 4]);
        assert_eq!(
            coverage(&[outer, inner], Rule::EvenOdd)[0],
            [100, 0, 50, 100]
        );
    }
}
