//! Points, affine transforms and paths.

use primateria_core::{Error, Result};

/// A point or vector, in a space where y grows downwards.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct P {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

pub(crate) fn p(x: f64, y: f64) -> P {
    P { x, y }
}

impl std::ops::Add for P {
    type Output = P;
    fn add(self, o: P) -> P {
        p(self.x + o.x, self.y + o.y)
    }
}

impl std::ops::Sub for P {
    type Output = P;
    fn sub(self, o: P) -> P {
        p(self.x - o.x, self.y - o.y)
    }
}

impl std::ops::Mul<f64> for P {
    type Output = P;
    fn mul(self, k: f64) -> P {
        p(self.x * k, self.y * k)
    }
}

impl P {
    pub(crate) fn dot(self, o: P) -> f64 {
        self.x * o.x + self.y * o.y
    }

    /// Positive when `o` is clockwise from this vector.
    pub(crate) fn cross(self, o: P) -> f64 {
        self.x * o.y - self.y * o.x
    }

    pub(crate) fn len(self) -> f64 {
        self.x.hypot(self.y)
    }

    /// Turned clockwise by `angle` radians.
    pub(crate) fn turned(self, angle: f64) -> P {
        let (sin, cos) = angle.sin_cos();
        p(self.x * cos - self.y * sin, self.x * sin + self.y * cos)
    }
}

/// `x' = a x + c y + e`, `y' = b x + d y + f`, as SVG's `matrix(a b c d e f)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Transform(pub(crate) [f64; 6]);

impl Transform {
    pub(crate) const IDENTITY: Transform = Transform([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub(crate) fn translate(x: f64, y: f64) -> Transform {
        Transform([1.0, 0.0, 0.0, 1.0, x, y])
    }

    pub(crate) fn scale(x: f64, y: f64) -> Transform {
        Transform([x, 0.0, 0.0, y, 0.0, 0.0])
    }

    /// The transform that does `inner` first and then this one.
    pub(crate) fn then(&self, inner: &Transform) -> Transform {
        let [a, b, c, d, e, f] = self.0;
        let [ia, ib, ic, id, ie, if_] = inner.0;
        Transform([
            a * ia + c * ib,
            b * ia + d * ib,
            a * ic + c * id,
            b * ic + d * id,
            a * ie + c * if_ + e,
            b * ie + d * if_ + f,
        ])
    }

    pub(crate) fn apply(&self, at: P) -> P {
        let [a, b, c, d, e, f] = self.0;
        p(a * at.x + c * at.y + e, b * at.x + d * at.y + f)
    }

    /// `None` when it flattens everything to a line, or is not finite.
    pub(crate) fn inverse(&self) -> Option<Transform> {
        let [a, b, c, d, e, f] = self.0;
        let det = a * d - b * c;
        if !det.is_finite() || det.abs() < 1e-18 {
            return None;
        }
        Some(Transform([
            d / det,
            -b / det,
            -c / det,
            a / det,
            (c * f - d * e) / det,
            (b * e - a * f) / det,
        ]))
    }

    /// The most it stretches a length.
    pub(crate) fn stretch(&self) -> f64 {
        let [a, b, c, d, ..] = self.0;
        let half = (a * a + b * b + c * c + d * d) / 2.0;
        let det = a * d - b * c;
        (half + (half * half - det * det).max(0.0).sqrt()).sqrt()
    }
}

/// A box with `min` at the top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rect {
    pub(crate) min: P,
    pub(crate) max: P,
}

impl Rect {
    pub(crate) fn new(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            min: p(x, y),
            max: p(x + width, y + height),
        }
    }

    pub(crate) fn width(&self) -> f64 {
        self.max.x - self.min.x
    }

    pub(crate) fn height(&self) -> f64 {
        self.max.y - self.min.y
    }

    /// The smallest box around `points`.
    pub(crate) fn around(points: impl IntoIterator<Item = P>) -> Option<Rect> {
        points.into_iter().fold(None, |rect: Option<Rect>, at| {
            Some(match rect {
                None => Rect { min: at, max: at },
                Some(Rect { min, max }) => Rect {
                    min: p(min.x.min(at.x), min.y.min(at.y)),
                    max: p(max.x.max(at.x), max.y.max(at.y)),
                },
            })
        })
    }

    pub(crate) fn corners(&self) -> [P; 4] {
        let (min, max) = (self.min, self.max);
        [min, p(max.x, min.y), max, p(min.x, max.y)]
    }

    /// The transform that puts the unit square on this box.
    pub(crate) fn of_unit(&self) -> Transform {
        Transform([
            self.width(),
            0.0,
            0.0,
            self.height(),
            self.min.x,
            self.min.y,
        ])
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Segment {
    Move(P),
    Line(P),
    Cubic(P, P, P),
    Close,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Path(pub(crate) Vec<Segment>);

/// A path's subpath as straight lines. A point is smooth when it is inside a
/// curve, where a stroke has no join.
#[derive(Debug, Clone, Default)]
pub(crate) struct Polyline {
    pub(crate) points: Vec<(P, bool)>,
    pub(crate) closed: bool,
}

impl Polyline {
    pub(crate) fn length(&self) -> f64 {
        let ends = self.points.iter().zip(self.points.iter().skip(1));
        let open: f64 = ends.map(|(a, b)| (b.0 - a.0).len()).sum();
        let last = self.points.last().filter(|_| self.closed);
        open + last.map_or(0.0, |last| (self.points[0].0 - last.0).len())
    }
}

/// The most lines one curve becomes.
const MAX_PIECES: f64 = 4096.0;
/// The most points the curves of a path, or its stroke, become.
pub(crate) const MAX_POINTS: usize = 1 << 22;

impl Path {
    pub(crate) fn rect(rect: Rect) -> Path {
        let [a, b, c, d] = rect.corners();
        Path(vec![
            Segment::Move(a),
            Segment::Line(b),
            Segment::Line(c),
            Segment::Line(d),
            Segment::Close,
        ])
    }

    /// An elliptical arc around `center` from `start` through `sweep` radians,
    /// clockwise if positive, on from the current point, its axes turned by
    /// `tilt`.
    pub(crate) fn arc(&mut self, center: P, radii: P, tilt: f64, start: f64, sweep: f64) {
        let pieces = (sweep.abs() / std::f64::consts::FRAC_PI_4)
            .ceil()
            .clamp(1.0, 16.0);
        let step = sweep / pieces;
        // How far the control points of a piece are along its tangents.
        let reach = 4.0 / 3.0 * (step / 4.0).tan();
        let place = |x: f64, y: f64| center + p(x * radii.x, y * radii.y).turned(tilt);
        for i in 0..pieces as usize {
            let (sin0, cos0) = (start + step * i as f64).sin_cos();
            let (sin1, cos1) = (start + step * (i + 1) as f64).sin_cos();
            self.0.push(Segment::Cubic(
                place(cos0 - reach * sin0, sin0 + reach * cos0),
                place(cos1 + reach * sin1, sin1 - reach * cos1),
                place(cos1, sin1),
            ));
        }
    }

    /// The path under `transform` as lines at most `tolerance` off, a curve's
    /// turning no more than `turn` radians from one to the next.
    pub(crate) fn flatten(
        &self,
        transform: &Transform,
        tolerance: f64,
        turn: f64,
    ) -> Result<Vec<Polyline>> {
        let mut out: Vec<Polyline> = Vec::new();
        let mut total = 0;
        let mut start = P::default();
        let mut at = P::default();
        let mut open = false;
        for segment in &self.0 {
            // Drawing on after a `Close` starts where the closed subpath did.
            if !open && !matches!(segment, Segment::Move(_) | Segment::Close) {
                out.push(Polyline {
                    points: vec![(start, false)],
                    closed: false,
                });
                (at, open) = (start, true);
            }
            match *segment {
                Segment::Move(to) => {
                    (start, open) = (transform.apply(to), false);
                }
                Segment::Line(to) => {
                    at = transform.apply(to);
                    out.last_mut().expect("open").points.push((at, false));
                }
                Segment::Cubic(b, c, d) => {
                    let (b, c, d) = (transform.apply(b), transform.apply(c), transform.apply(d));
                    let bend = (at - b * 2.0 + c).len().max((b - c * 2.0 + d).len());
                    let angle = |u: P, v: P| u.cross(v).atan2(u.dot(v)).abs();
                    let turned = angle(b - at, c - b) + angle(c - b, d - c);
                    let pieces = (0.75 * bend / tolerance).sqrt().max(turned / turn);
                    let pieces = pieces.ceil().clamp(1.0, MAX_PIECES);
                    total += pieces as usize;
                    if total > MAX_POINTS {
                        return Err(Error::LimitExceeded("svg: points"));
                    }
                    let points = &mut out.last_mut().expect("open").points;
                    for i in 1..pieces as usize {
                        points.push((on_cubic([at, b, c, d], i as f64 / pieces), true));
                    }
                    at = d;
                    points.push((at, false));
                }
                Segment::Close => {
                    if !open {
                        // Of no length, but a stroke's caps make it a dot.
                        out.push(Polyline {
                            points: vec![(start, false)],
                            closed: false,
                        });
                    }
                    out.last_mut().expect("open").closed = true;
                    open = false;
                }
            }
        }
        Ok(out)
    }

    /// The smallest box around the path, without its stroke.
    pub(crate) fn bounds(&self, transform: &Transform) -> Option<Rect> {
        let mut at = P::default();
        let mut points = Vec::new();
        for segment in &self.0 {
            match *segment {
                Segment::Move(to) | Segment::Line(to) => {
                    at = transform.apply(to);
                    points.push(at);
                }
                Segment::Cubic(b, c, d) => {
                    let (b, c, d) = (transform.apply(b), transform.apply(c), transform.apply(d));
                    for t in turns(at.x, b.x, c.x, d.x)
                        .into_iter()
                        .chain(turns(at.y, b.y, c.y, d.y))
                    {
                        points.push(on_cubic([at, b, c, d], t));
                    }
                    at = d;
                    points.push(at);
                }
                Segment::Close => {}
            }
        }
        Rect::around(points)
    }
}

fn on_cubic([a, b, c, d]: [P; 4], t: f64) -> P {
    let u = 1.0 - t;
    a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t)
}

/// Where between 0 and 1 a cubic with these ordinates turns back; 0 for none.
fn turns(a: f64, b: f64, c: f64, d: f64) -> [f64; 2] {
    let (k2, k1, k0) = (d - a + 3.0 * (b - c), a - 2.0 * b + c, b - a);
    let root = (k1 * k1 - k2 * k0).max(0.0).sqrt();
    // The form that stays exact when `k2` is small.
    let q = -(k1 + root.copysign(k1));
    [q / k2, k0 / q].map(|t| if t > 0.0 && t < 1.0 { t } else { 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transforms_nest_and_invert() {
        let t = Transform::translate(3.0, 4.0).then(&Transform::scale(2.0, 5.0));
        assert_eq!(t.apply(p(1.0, 1.0)), p(5.0, 9.0));
        assert_eq!(t.inverse().unwrap().apply(p(5.0, 9.0)), p(1.0, 1.0));
        assert_eq!(t.stretch(), 5.0);
        assert_eq!(Transform::scale(1.0, 0.0).inverse(), None);
    }

    #[test]
    fn a_circle_of_arcs_stays_on_its_radius() {
        let mut path = Path(vec![Segment::Move(p(100.0, 0.0))]);
        path.arc(
            P::default(),
            p(100.0, 100.0),
            0.0,
            0.0,
            std::f64::consts::TAU,
        );
        let lines = path.flatten(&Transform::IDENTITY, 0.01, 0.1).unwrap();
        assert!(lines[0].points.len() > 40);
        for (at, _) in &lines[0].points {
            assert!((at.len() - 100.0).abs() < 0.001, "{at:?}");
        }
        let bounds = path.bounds(&Transform::IDENTITY).unwrap();
        assert!((bounds.width() - 200.0).abs() < 1e-3);
        assert!((bounds.height() - 200.0).abs() < 1e-3);
    }
}
