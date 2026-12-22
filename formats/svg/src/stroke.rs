//! The outline of a stroke, as polygons to fill.

use std::f64::consts::PI;

use primateria_core::{Error, Result};

use crate::geometry::{p, Polyline, MAX_POINTS, P};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) enum Cap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) enum Join {
    #[default]
    Miter,
    Round,
    Bevel,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Pen {
    /// Half the width.
    pub(crate) reach: f64,
    pub(crate) cap: Cap,
    pub(crate) join: Join,
    pub(crate) miter_limit: f64,
    /// The angle between the points of a round join or cap.
    pub(crate) step: f64,
}

/// The unit vector left of direction `d`.
fn left(d: P) -> P {
    p(d.y, -d.x)
}

impl Pen {
    /// The polygons of the stroke of `lines`. All wind the same way, so a
    /// nonzero fill of them together is the stroke.
    pub(crate) fn outline(&self, lines: &[Polyline]) -> Result<Vec<Vec<P>>> {
        let mut out = Vec::new();
        let (mut done, mut total) = (0, 0);
        for line in lines {
            self.one(line, &mut out);
            total += out[done..].iter().map(Vec::len).sum::<usize>();
            done = out.len();
            if total > MAX_POINTS {
                return Err(Error::LimitExceeded("svg: points"));
            }
        }
        Ok(out)
    }

    fn one(&self, line: &Polyline, out: &mut Vec<Vec<P>>) {
        let mut points: Vec<(P, bool)> = Vec::with_capacity(line.points.len());
        for &(at, smooth) in &line.points {
            match points.last_mut() {
                Some((last, was)) if (at - *last).len() < 1e-9 => *was &= smooth,
                _ => points.push((at, smooth)),
            }
        }
        let first = points[0].0;
        let mut closed = line.closed;
        while closed && points.len() > 1 && (points[points.len() - 1].0 - first).len() < 1e-9 {
            points.pop();
        }
        if points.len() == 1 {
            if line.points.len() > 1 || line.closed {
                self.dot(first, out);
            }
            return;
        }
        closed &= points.len() > 1;
        let mut back = points.clone();
        back.reverse();
        if closed {
            for side in [points, back] {
                let mut polygon = Vec::with_capacity(side.len() + 8);
                let n = side.len();
                for i in 0..n {
                    self.join(
                        side[(i + n - 1) % n].0,
                        side[i],
                        side[(i + 1) % n].0,
                        &mut polygon,
                    );
                }
                out.push(polygon);
            }
        } else {
            let mut polygon = Vec::with_capacity(points.len() * 2 + 8);
            for side in [points, back] {
                for three in side.windows(3) {
                    self.join(three[0].0, three[1], three[2].0, &mut polygon);
                }
                let (from, to) = (side[side.len() - 2].0, side[side.len() - 1].0);
                self.cap(to, unit(to - from), &mut polygon);
            }
            out.push(polygon);
        }
    }

    /// A subpath of no length: its caps make a dot, unless they are flat.
    fn dot(&self, at: P, out: &mut Vec<Vec<P>>) {
        if self.cap != Cap::Butt {
            let mut polygon = Vec::new();
            self.cap(at, p(1.0, 0.0), &mut polygon);
            self.cap(at, p(-1.0, 0.0), &mut polygon);
            out.push(polygon);
        }
    }

    fn arc(&self, at: P, from: P, angle: f64, out: &mut Vec<P>) {
        // Past the limit the outline is an error: no need for more points.
        let step = if out.len() > MAX_POINTS {
            PI
        } else {
            self.step
        };
        let pieces = (angle / step).ceil().max(1.0);
        for i in 0..=pieces as usize {
            out.push(at + from.turned(angle * i as f64 / pieces) * self.reach);
        }
    }

    /// The end of a line that arrives at `at` in direction `d`, from its left
    /// side to its right.
    fn cap(&self, at: P, d: P, out: &mut Vec<P>) {
        let side = left(d) * self.reach;
        match self.cap {
            Cap::Butt => out.extend([at + side, at - side]),
            Cap::Square => {
                let end = at + d * self.reach;
                out.extend([end + side, end - side]);
            }
            Cap::Round => self.arc(at, left(d), PI, out),
        }
    }

    /// The left side of the corner at `at`, inside a curve if `smooth`.
    fn join(&self, before: P, (at, smooth): (P, bool), after: P, out: &mut Vec<P>) {
        let (d0, d1) = (unit(at - before), unit(after - at));
        let (n0, n1) = (left(d0), left(d1));
        let (cross, dot) = (d0.cross(d1), d0.dot(d1));
        // Where the two sides, or their extensions, meet.
        let corner = at + (n0 + n1) * (self.reach / (1.0 + dot));
        if cross.abs() < 1e-9 && dot > 0.0 {
            out.push(corner);
        } else if cross < 0.0 && dot > -1.0 + 1e-12 {
            // The inside of the corner. Going by the point itself keeps the
            // outline winding one way when the lines are too short to meet.
            let needed = self.reach * -cross / (1.0 + dot);
            if needed <= (at - before).len().min((after - at).len()) {
                out.push(corner);
            } else {
                out.extend([at + n0 * self.reach, at, at + n1 * self.reach]);
            }
        } else if smooth || self.join == Join::Round {
            self.arc(at, n0, cross.abs().atan2(dot), out);
        } else if self.join == Join::Miter
            && 2.0 <= self.miter_limit * self.miter_limit * (1.0 + dot)
        {
            out.push(corner);
        } else {
            out.extend([at + n0 * self.reach, at + n1 * self.reach]);
        }
    }
}

fn unit(v: P) -> P {
    v * (1.0 / v.len())
}

/// The lengths of the dashes and the gaps between, by turns.
pub(crate) struct Dashes<'a> {
    pub(crate) lengths: &'a [f64],
    pub(crate) offset: f64,
}

impl Dashes<'_> {
    /// The dashes of `line`, or `None` when they are more than `most`.
    pub(crate) fn cut(&self, line: &Polyline, most: f64) -> Option<Vec<Polyline>> {
        let mut points = line.points.clone();
        if line.closed {
            points.push(points[0]);
        }
        // An odd number of lengths goes around twice.
        let n = self.lengths.len();
        let total = self.lengths.iter().sum::<f64>() * (1 + n % 2) as f64;
        let whole: f64 = points.windows(2).map(|w| (w[1].0 - w[0].0).len()).sum();
        let count = whole / total * n as f64 * 2.0;
        if count.is_nan() || count > most {
            return None;
        }
        let mut left = self.offset.rem_euclid(total);
        let mut at = 0;
        while left >= self.lengths[at % n] {
            left -= self.lengths[at % n];
            at += 1;
            if at > 4 * n {
                break;
            }
        }
        let mut left = (self.lengths[at % n] - left).max(0.0);
        let mut out = Vec::new();
        let start = |at: (P, bool)| Polyline {
            points: vec![at],
            closed: false,
        };
        let started = at % 2 == 0;
        let mut dash = started.then(|| start((points[0].0, false)));
        for pair in points.windows(2) {
            let ((from, _), (to, smooth)) = (pair[0], pair[1]);
            let length = (to - from).len();
            let mut done = 0.0;
            while length - done > left {
                done += left;
                let here = (from + (to - from) * (done / length), false);
                match dash.take() {
                    Some(mut dash) => {
                        dash.points.push(here);
                        out.push(dash);
                    }
                    None => dash = Some(start(here)),
                }
                at += 1;
                left = self.lengths[at % n];
            }
            left -= length - done;
            if let Some(dash) = &mut dash {
                dash.points.push((to, smooth));
            }
        }
        if let Some(mut dash) = dash.filter(|dash| dash.points.len() > 1) {
            // A dash that goes on over the start of a closed line is one.
            if line.closed && started {
                if out.is_empty() {
                    return Some(vec![line.clone()]);
                }
                let first = out.remove(0);
                dash.points.extend(&first.points[1..]);
            }
            out.push(dash);
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(points: &[(f64, f64)], closed: bool) -> Polyline {
        Polyline {
            points: points.iter().map(|&(x, y)| (p(x, y), false)).collect(),
            closed,
        }
    }

    fn area(polygon: &[P]) -> f64 {
        let next = polygon.iter().cycle().skip(1);
        polygon
            .iter()
            .zip(next)
            .map(|(a, b)| a.cross(*b))
            .sum::<f64>()
            / 2.0
    }

    fn stroked(points: &[(f64, f64)], closed: bool, cap: Cap, join: Join) -> f64 {
        let pen = Pen {
            reach: 1.0,
            cap,
            join,
            miter_limit: 4.0,
            step: 0.01,
        };
        let out = pen.outline(&[line(points, closed)]).unwrap();
        out.iter().map(|polygon| area(polygon)).sum()
    }

    #[test]
    fn areas_of_strokes() {
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-3, "{a} {b}");
        let straight = [(0.0, 0.0), (10.0, 0.0)];
        near(stroked(&straight, false, Cap::Butt, Join::Miter), 20.0);
        near(stroked(&straight, false, Cap::Square, Join::Miter), 24.0);
        near(
            stroked(&straight, false, Cap::Round, Join::Miter),
            20.0 + PI,
        );
        for corner in [
            [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)],
            [(10.0, 10.0), (10.0, 0.0), (0.0, 0.0)],
        ] {
            near(stroked(&corner, false, Cap::Butt, Join::Miter), 40.0);
            near(stroked(&corner, false, Cap::Butt, Join::Bevel), 39.5);
            near(
                stroked(&corner, false, Cap::Butt, Join::Round),
                39.0 + PI / 4.0,
            );
        }
        let square = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        near(stroked(&square, true, Cap::Butt, Join::Miter), 80.0);
        let dot = [(3.0, 3.0), (3.0, 3.0)];
        near(stroked(&dot, false, Cap::Round, Join::Miter), PI);
        near(stroked(&dot, false, Cap::Square, Join::Miter), 4.0);
        near(stroked(&dot, false, Cap::Butt, Join::Miter), 0.0);
    }

    #[test]
    fn dashes_go_around_corners() {
        let dashes = Dashes {
            lengths: &[3.0, 1.0],
            offset: 1.0,
        };
        let spans = |points: &[(f64, f64)], closed: bool| -> Vec<Vec<(f64, f64)>> {
            let cut = dashes.cut(&line(points, closed), 100.0).unwrap();
            let points = |dash: &Polyline| dash.points.iter().map(|(at, _)| (at.x, at.y)).collect();
            cut.iter().map(points).collect()
        };
        assert_eq!(
            spans(&[(0.0, 0.0), (4.0, 0.0), (4.0, 4.0)], false),
            [
                vec![(0.0, 0.0), (2.0, 0.0)],
                vec![(3.0, 0.0), (4.0, 0.0), (4.0, 2.0)],
                vec![(4.0, 3.0), (4.0, 4.0)],
            ]
        );
        assert_eq!(
            spans(&[(0.0, 0.0), (3.0, 0.0), (3.0, 1.0), (0.0, 1.0)], true),
            [
                vec![(3.0, 0.0), (3.0, 1.0), (1.0, 1.0)],
                vec![(0.0, 1.0), (0.0, 0.0), (2.0, 0.0)],
            ]
        );
    }
}
