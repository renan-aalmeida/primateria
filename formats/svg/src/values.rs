//! The small languages inside attributes: numbers, lengths, colours,
//! transforms and path data.

use crate::geometry::{p, Path, Segment, Transform, P};

/// Reads numbers and names one after another.
pub(crate) struct Scan<'s> {
    s: &'s str,
}

impl<'s> Scan<'s> {
    pub(crate) fn new(s: &'s str) -> Self {
        Scan { s }
    }

    fn space(&mut self) {
        self.s = self
            .s
            .trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
    }

    pub(crate) fn done(&mut self) -> bool {
        self.space();
        self.s.is_empty()
    }

    /// The next number, which ends where another can begin: `1.5.5-2` is three.
    pub(crate) fn number(&mut self) -> Option<f64> {
        self.space();
        let bytes = self.s.as_bytes();
        let digits = |from: usize| {
            let digits = bytes[from..].iter().take_while(|b| b.is_ascii_digit());
            from + digits.count()
        };
        let start = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
        let mut end = digits(start);
        let mut any = end > start;
        if bytes.get(end) == Some(&b'.') {
            let after = digits(end + 1);
            any |= after > end + 1;
            end = after;
        }
        if !any {
            return None;
        }
        if matches!(bytes.get(end), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
            let after = digits(end + 1 + sign);
            if after > end + 1 + sign {
                end = after;
            }
        }
        let (number, rest) = self.s.split_at(end);
        self.s = rest;
        number
            .parse()
            .ok()
            .filter(|number: &f64| number.is_finite())
    }

    /// A `0` or `1`, which needs nothing between it and what follows.
    fn flag(&mut self) -> Option<bool> {
        self.space();
        let flag = match self.s.as_bytes().first()? {
            b'0' => false,
            b'1' => true,
            _ => return None,
        };
        self.s = &self.s[1..];
        Some(flag)
    }

    /// Letters and `%`, right where the last value ended.
    fn unit(&mut self) -> &'s str {
        let end = self
            .s
            .find(|c: char| !(c.is_ascii_alphabetic() || c == '%'))
            .unwrap_or(self.s.len());
        let (unit, rest) = self.s.split_at(end);
        self.s = rest;
        unit
    }

    /// A number and its unit.
    pub(crate) fn length(&mut self) -> Option<Length> {
        let number = self.number()?;
        Length::with_unit(number, self.unit())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Length {
    Px(f64),
    /// Of the font's size.
    Em(f64),
    /// As a fraction: 1 is 100%.
    Percent(f64),
}

impl Length {
    fn with_unit(number: f64, unit: &str) -> Option<Length> {
        let per = match unit.to_ascii_lowercase().as_str() {
            "" | "px" => 1.0,
            "pt" => 4.0 / 3.0,
            "pc" => 16.0,
            "in" => 96.0,
            "cm" => 96.0 / 2.54,
            "mm" => 96.0 / 25.4,
            "q" => 96.0 / 101.6,
            "rem" => 16.0,
            "em" => return Some(Length::Em(number)),
            "ex" | "ch" => return Some(Length::Em(number / 2.0)),
            "%" => return Some(Length::Percent(number / 100.0)),
            _ => return None,
        };
        Some(Length::Px(number * per))
    }

    pub(crate) fn parse(text: &str) -> Option<Length> {
        let mut scan = Scan::new(text);
        scan.length().filter(|_| scan.done())
    }

    /// In pixels, with what 100% is.
    pub(crate) fn px(self, font_size: f64, whole: f64) -> f64 {
        match self {
            Length::Px(px) => px,
            Length::Em(em) => em * font_size,
            Length::Percent(part) => part * whole,
        }
    }
}

/// A number, or a percentage as a fraction.
pub(crate) fn ratio(text: &str) -> Option<f64> {
    match Length::parse(text)? {
        Length::Px(number) => Some(number),
        Length::Percent(part) => Some(part),
        Length::Em(_) => None,
    }
}

/// Red, green, blue and alpha, from 0 to 1.
pub(crate) type Color = [f32; 4];

pub(crate) const BLACK: Color = [0.0, 0.0, 0.0, 1.0];

fn rgb(number: u32) -> Color {
    let channel = |shift: u32| (number >> shift & 255) as f32 / 255.0;
    [channel(16), channel(8), channel(0), 1.0]
}

/// A colour, but for `currentColor`; `None` if it is not one.
pub(crate) fn color(text: &str) -> Option<Color> {
    let text = text.trim().to_ascii_lowercase();
    if let Some(hex) = text.strip_prefix('#') {
        let number = u32::from_str_radix(hex, 16).ok()?;
        let wide = |digits: u32| {
            (0..digits).fold(0, |all, i| {
                all | (((number >> (4 * i)) & 15) * 17) << (8 * i)
            })
        };
        let number = match hex.len() {
            3 => wide(3) << 8 | 255,
            4 => wide(4),
            6 => number << 8 | 255,
            8 => number,
            _ => return None,
        };
        let [r, g, b, _] = rgb(number >> 8);
        return Some([r, g, b, (number & 255) as f32 / 255.0]);
    }
    if let Some((name, args)) = text.split_once('(') {
        let args = args.strip_suffix(')')?.replace('/', " ");
        let mut scan = Scan::new(&args);
        let mut parts = Vec::new();
        while !scan.done() {
            let number = scan.number()?;
            parts.push((number, scan.unit()));
        }
        let alpha = match parts.get(3) {
            None => 1.0,
            Some((part, "%")) => part / 100.0,
            Some((part, _)) => *part,
        };
        let of = |i: usize, whole: f64| {
            let (part, unit) = *parts.get(i)?;
            let whole = if unit == "%" { 100.0 } else { whole };
            Some((part / whole).clamp(0.0, 1.0))
        };
        let [r, g, b] = match name.trim_end() {
            // Channels are whole levels, as in browsers.
            "rgb" | "rgba" => [of(0, 255.0)?, of(1, 255.0)?, of(2, 255.0)?],
            "hsl" | "hsla" => {
                let (hue, unit) = *parts.first()?;
                let hue = match unit {
                    "" | "deg" => hue,
                    "turn" => hue * 360.0,
                    "rad" => hue.to_degrees(),
                    _ => return None,
                };
                let (s, l) = (of(1, 100.0)?, of(2, 100.0)?);
                [0.0, 8.0, 4.0].map(|n| {
                    let k = (n + hue / 30.0).rem_euclid(12.0);
                    l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
                })
            }
            _ => return None,
        };
        let level = |c: f64| ((c * 255.0).round() / 255.0) as f32;
        return Some([level(r), level(g), level(b), alpha.clamp(0.0, 1.0) as f32]);
    }
    if text == "transparent" {
        return Some([0.0; 4]);
    }
    let at = NAMED.binary_search_by_key(&text.as_str(), |(name, _)| name);
    at.ok().map(|at| rgb(NAMED[at].1))
}

/// The colour keywords of CSS, sorted.
#[rustfmt::skip]
const NAMED: [(&str, u32); 148] = [
    ("aliceblue", 0xf0f8ff), ("antiquewhite", 0xfaebd7), ("aqua", 0x00ffff),
    ("aquamarine", 0x7fffd4), ("azure", 0xf0ffff), ("beige", 0xf5f5dc),
    ("bisque", 0xffe4c4), ("black", 0x000000), ("blanchedalmond", 0xffebcd),
    ("blue", 0x0000ff), ("blueviolet", 0x8a2be2), ("brown", 0xa52a2a),
    ("burlywood", 0xdeb887), ("cadetblue", 0x5f9ea0), ("chartreuse", 0x7fff00),
    ("chocolate", 0xd2691e), ("coral", 0xff7f50), ("cornflowerblue", 0x6495ed),
    ("cornsilk", 0xfff8dc), ("crimson", 0xdc143c), ("cyan", 0x00ffff),
    ("darkblue", 0x00008b), ("darkcyan", 0x008b8b), ("darkgoldenrod", 0xb8860b),
    ("darkgray", 0xa9a9a9), ("darkgreen", 0x006400), ("darkgrey", 0xa9a9a9),
    ("darkkhaki", 0xbdb76b), ("darkmagenta", 0x8b008b), ("darkolivegreen", 0x556b2f),
    ("darkorange", 0xff8c00), ("darkorchid", 0x9932cc), ("darkred", 0x8b0000),
    ("darksalmon", 0xe9967a), ("darkseagreen", 0x8fbc8f), ("darkslateblue", 0x483d8b),
    ("darkslategray", 0x2f4f4f), ("darkslategrey", 0x2f4f4f), ("darkturquoise", 0x00ced1),
    ("darkviolet", 0x9400d3), ("deeppink", 0xff1493), ("deepskyblue", 0x00bfff),
    ("dimgray", 0x696969), ("dimgrey", 0x696969), ("dodgerblue", 0x1e90ff),
    ("firebrick", 0xb22222), ("floralwhite", 0xfffaf0), ("forestgreen", 0x228b22),
    ("fuchsia", 0xff00ff), ("gainsboro", 0xdcdcdc), ("ghostwhite", 0xf8f8ff),
    ("gold", 0xffd700), ("goldenrod", 0xdaa520), ("gray", 0x808080),
    ("green", 0x008000), ("greenyellow", 0xadff2f), ("grey", 0x808080),
    ("honeydew", 0xf0fff0), ("hotpink", 0xff69b4), ("indianred", 0xcd5c5c),
    ("indigo", 0x4b0082), ("ivory", 0xfffff0), ("khaki", 0xf0e68c),
    ("lavender", 0xe6e6fa), ("lavenderblush", 0xfff0f5), ("lawngreen", 0x7cfc00),
    ("lemonchiffon", 0xfffacd), ("lightblue", 0xadd8e6), ("lightcoral", 0xf08080),
    ("lightcyan", 0xe0ffff), ("lightgoldenrodyellow", 0xfafad2), ("lightgray", 0xd3d3d3),
    ("lightgreen", 0x90ee90), ("lightgrey", 0xd3d3d3), ("lightpink", 0xffb6c1),
    ("lightsalmon", 0xffa07a), ("lightseagreen", 0x20b2aa), ("lightskyblue", 0x87cefa),
    ("lightslategray", 0x778899), ("lightslategrey", 0x778899), ("lightsteelblue", 0xb0c4de),
    ("lightyellow", 0xffffe0), ("lime", 0x00ff00), ("limegreen", 0x32cd32),
    ("linen", 0xfaf0e6), ("magenta", 0xff00ff), ("maroon", 0x800000),
    ("mediumaquamarine", 0x66cdaa), ("mediumblue", 0x0000cd), ("mediumorchid", 0xba55d3),
    ("mediumpurple", 0x9370db), ("mediumseagreen", 0x3cb371), ("mediumslateblue", 0x7b68ee),
    ("mediumspringgreen", 0x00fa9a), ("mediumturquoise", 0x48d1cc), ("mediumvioletred", 0xc71585),
    ("midnightblue", 0x191970), ("mintcream", 0xf5fffa), ("mistyrose", 0xffe4e1),
    ("moccasin", 0xffe4b5), ("navajowhite", 0xffdead), ("navy", 0x000080),
    ("oldlace", 0xfdf5e6), ("olive", 0x808000), ("olivedrab", 0x6b8e23),
    ("orange", 0xffa500), ("orangered", 0xff4500), ("orchid", 0xda70d6),
    ("palegoldenrod", 0xeee8aa), ("palegreen", 0x98fb98), ("paleturquoise", 0xafeeee),
    ("palevioletred", 0xdb7093), ("papayawhip", 0xffefd5), ("peachpuff", 0xffdab9),
    ("peru", 0xcd853f), ("pink", 0xffc0cb), ("plum", 0xdda0dd),
    ("powderblue", 0xb0e0e6), ("purple", 0x800080), ("rebeccapurple", 0x663399),
    ("red", 0xff0000), ("rosybrown", 0xbc8f8f), ("royalblue", 0x4169e1),
    ("saddlebrown", 0x8b4513), ("salmon", 0xfa8072), ("sandybrown", 0xf4a460),
    ("seagreen", 0x2e8b57), ("seashell", 0xfff5ee), ("sienna", 0xa0522d),
    ("silver", 0xc0c0c0), ("skyblue", 0x87ceeb), ("slateblue", 0x6a5acd),
    ("slategray", 0x708090), ("slategrey", 0x708090), ("snow", 0xfffafa),
    ("springgreen", 0x00ff7f), ("steelblue", 0x4682b4), ("tan", 0xd2b48c),
    ("teal", 0x008080), ("thistle", 0xd8bfd8), ("tomato", 0xff6347),
    ("turquoise", 0x40e0d0), ("violet", 0xee82ee), ("wheat", 0xf5deb3),
    ("white", 0xffffff), ("whitesmoke", 0xf5f5f5), ("yellow", 0xffff00),
    ("yellowgreen", 0x9acd32),
];

/// A `transform` attribute or property; `None` if any of it is malformed.
pub(crate) fn transform(text: &str) -> Option<Transform> {
    let mut out = Transform::IDENTITY;
    let mut rest = text.trim();
    if rest == "none" {
        return Some(out);
    }
    while !rest.is_empty() {
        let (name, after) = rest.split_once('(')?;
        let (args, after) = after.split_once(')')?;
        rest = after.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        let mut scan = Scan::new(args);
        let mut n = Vec::new();
        while !scan.done() {
            let number = scan.number()?;
            n.push(match scan.unit() {
                "" | "px" | "deg" => number,
                "rad" => number.to_degrees(),
                "turn" => number * 360.0,
                unit => Length::with_unit(number, unit).map(|length| length.px(16.0, 0.0))?,
            });
        }
        let tan = |degrees: f64| degrees.to_radians().tan();
        let one = match (name.trim(), n.as_slice()) {
            ("matrix", &[a, b, c, d, e, f]) => Transform([a, b, c, d, e, f]),
            ("translate", &[x]) | ("translateX", &[x]) => Transform::translate(x, 0.0),
            ("translate", &[x, y]) => Transform::translate(x, y),
            ("translateY", &[y]) => Transform::translate(0.0, y),
            ("scale", &[k]) => Transform::scale(k, k),
            ("scale", &[x, y]) => Transform::scale(x, y),
            ("scaleX", &[x]) => Transform::scale(x, 1.0),
            ("scaleY", &[y]) => Transform::scale(1.0, y),
            ("rotate", &[angle]) => rotate(angle),
            ("rotate", &[angle, x, y]) => Transform::translate(x, y)
                .then(&rotate(angle))
                .then(&Transform::translate(-x, -y)),
            ("skewX", &[angle]) => Transform([1.0, 0.0, tan(angle), 1.0, 0.0, 0.0]),
            ("skewY", &[angle]) => Transform([1.0, tan(angle), 0.0, 1.0, 0.0, 0.0]),
            _ => return None,
        };
        out = out.then(&one);
    }
    Some(out)
}

fn rotate(degrees: f64) -> Transform {
    // Exact for right angles, so that what is straight stays on the pixels.
    let (sin, cos) = match degrees.rem_euclid(360.0) {
        0.0 => (0.0, 1.0),
        90.0 => (1.0, 0.0),
        180.0 => (0.0, -1.0),
        270.0 => (-1.0, 0.0),
        other => other.to_radians().sin_cos(),
    };
    Transform([cos, sin, -sin, cos, 0.0, 0.0])
}

/// The path of a `d` attribute, up to its first error, as SVG says to draw it.
pub(crate) fn path(text: &str) -> Path {
    let mut out = Path::default();
    let _ = draw(&mut Scan::new(text), &mut out);
    out
}

fn draw(scan: &mut Scan, out: &mut Path) -> Option<()> {
    let (mut start, mut at) = (P::default(), P::default());
    // The control point that a smooth curve mirrors, and the command it is of.
    let mut control = (P::default(), b' ');
    let mut command = b' ';
    while !scan.done() {
        let next = scan.s.as_bytes()[0];
        if next.is_ascii_alphabetic() {
            command = next;
            scan.s = &scan.s[1..];
        } else if matches!(command, b'z' | b'Z' | b' ') {
            return None;
        }
        if out.0.is_empty() && !matches!(command, b'm' | b'M') {
            return None;
        }
        let from = if command.is_ascii_lowercase() {
            at
        } else {
            P::default()
        };
        let mut point = || Some(from + p(scan.number()?, scan.number()?));
        let mirrored = |of: [u8; 2]| match of.contains(&control.1) {
            true => at + (at - control.0),
            false => at,
        };
        let kind = command.to_ascii_lowercase();
        let mut cubic = |b: P, c: P, d: P| out.0.push(Segment::Cubic(b, c, d));
        let quadratic = |q: P, to: P| (at + (q - at) * (2.0 / 3.0), to + (q - to) * (2.0 / 3.0));
        let mut kept = P::default();
        match kind {
            b'm' => {
                at = point()?;
                start = at;
                out.0.push(Segment::Move(at));
                // More pairs are lines.
                command = if command == b'm' { b'l' } else { b'L' };
            }
            b'l' => {
                at = point()?;
                out.0.push(Segment::Line(at));
            }
            b'h' => {
                at.x = from.x + scan.number()?;
                out.0.push(Segment::Line(at));
            }
            b'v' => {
                at.y = from.y + scan.number()?;
                out.0.push(Segment::Line(at));
            }
            b'c' => {
                let (b, c, d) = (point()?, point()?, point()?);
                cubic(b, c, d);
                (kept, at) = (c, d);
            }
            b's' => {
                let (b, c, d) = (mirrored([b'c', b's']), point()?, point()?);
                cubic(b, c, d);
                (kept, at) = (c, d);
            }
            b'q' => {
                let (q, to) = (point()?, point()?);
                let (b, c) = quadratic(q, to);
                cubic(b, c, to);
                (kept, at) = (q, to);
            }
            b't' => {
                let (q, to) = (mirrored([b'q', b't']), point()?);
                let (b, c) = quadratic(q, to);
                cubic(b, c, to);
                (kept, at) = (q, to);
            }
            b'a' => {
                let radii = p(scan.number()?.abs(), scan.number()?.abs());
                let tilt = scan.number()?.to_radians();
                let (large, clockwise) = (scan.flag()?, scan.flag()?);
                let to = from + p(scan.number()?, scan.number()?);
                arc(out, at, radii, tilt, large, clockwise, to);
                at = to;
            }
            b'z' => {
                out.0.push(Segment::Close);
                at = start;
            }
            _ => return None,
        }
        control = (kept, kind);
    }
    Some(())
}

/// An arc between two points, as SVG 2 appendix B.2.4 finds its centre.
fn arc(out: &mut Path, from: P, radii: P, tilt: f64, large: bool, clockwise: bool, to: P) {
    if from == to {
        return;
    }
    if radii.x == 0.0 || radii.y == 0.0 {
        out.0.push(Segment::Line(to));
        return;
    }
    // Where the ellipse is a unit circle.
    let unit = |v: P| {
        let v = v.turned(-tilt);
        p(v.x / radii.x, v.y / radii.y)
    };
    let half = unit((from - to) * 0.5);
    let far = half.len();
    // Radii too small to reach are made just large enough.
    let grown = far.max(1.0);
    let half = half * (1.0 / grown);
    let side = (1.0 / half.dot(half) - 1.0).max(0.0).sqrt();
    let side = if large == clockwise { -side } else { side };
    let center = p(half.y, -half.x) * side;
    let (first, last) = (half - center, half * -1.0 - center);
    let start = first.y.atan2(first.x);
    let mut sweep = last.y.atan2(last.x) - start;
    if clockwise && sweep < 0.0 {
        sweep += std::f64::consts::TAU;
    } else if !clockwise && sweep > 0.0 {
        sweep -= std::f64::consts::TAU;
    }
    let radii = radii * grown;
    let center = p(center.x * radii.x, center.y * radii.y).turned(tilt) + (from + to) * 0.5;
    out.arc(center, radii, tilt, start, sweep);
    // Rounding must not leave a gap.
    if let Some(Segment::Cubic(.., end)) = out.0.last_mut() {
        *end = to;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Rect;

    #[test]
    fn numbers_and_lengths() {
        let mut scan = Scan::new("1.5.5-2e1,+3e, 4");
        let numbers: Vec<f64> = std::iter::from_fn(|| scan.number()).collect();
        assert_eq!(numbers, [1.5, 0.5, -20.0, 3.0]);
        assert_eq!(Length::parse("1in"), Some(Length::Px(96.0)));
        assert_eq!(Length::parse(" 50% "), Some(Length::Percent(0.5)));
        assert_eq!(Length::parse("2em").unwrap().px(10.0, 0.0), 20.0);
        assert_eq!(Length::parse("5 5"), None);
        assert_eq!(Length::parse("5vw"), None);
    }

    #[test]
    fn colors() {
        assert!(NAMED.is_sorted());
        let bytes = |text: &str| color(text).map(|c| c.map(|c| (c * 255.0).round() as u8));
        assert_eq!(bytes("#F80"), Some([255, 136, 0, 255]));
        assert_eq!(bytes("#ff880080"), Some([255, 136, 0, 128]));
        assert_eq!(bytes("#f808"), Some([255, 136, 0, 136]));
        assert_eq!(bytes("rgb(255, 50%, 0)"), Some([255, 128, 0, 255]));
        assert_eq!(bytes("rgb(1 2 3 / 50%)"), Some([1, 2, 3, 128]));
        assert_eq!(bytes("hsl(120, 100%, 25%)"), Some([0, 128, 0, 255]));
        assert_eq!(bytes("RebeccaPurple"), Some([102, 51, 153, 255]));
        assert_eq!(bytes("#12"), None);
        assert_eq!(bytes("url(#a)"), None);
    }

    #[test]
    fn transforms() {
        let at = |text: &str| transform(text).unwrap().apply(p(1.0, 2.0));
        assert_eq!(at("translate(10) scale(2, 3)"), p(12.0, 6.0));
        assert_eq!(at("rotate(90),translate(5px 5px)"), p(-7.0, 6.0));
        assert_eq!(at("rotate(180 1 1)"), p(1.0, 0.0));
        assert_eq!(at("matrix(1 0 0 1 5 6)"), p(6.0, 8.0));
        assert_eq!(transform("scale(1"), None);
        assert_eq!(transform("scale()"), None);
    }

    #[test]
    fn path_commands() {
        use Segment::{Close, Cubic, Line, Move};
        assert_eq!(
            path("m1 1 2 0h1V5zl1 1").0,
            [
                Move(p(1.0, 1.0)),
                Line(p(3.0, 1.0)),
                Line(p(4.0, 1.0)),
                Line(p(4.0, 5.0)),
                Close,
                Line(p(2.0, 2.0)),
            ]
        );
        assert_eq!(
            path("M0 0C0 1 1 2 3 3S5 5 6 6T9 9L1 oops").0[1..3],
            [
                Cubic(p(0.0, 1.0), p(1.0, 2.0), p(3.0, 3.0)),
                Cubic(p(5.0, 4.0), p(5.0, 5.0), p(6.0, 6.0)),
            ]
        );
        assert_eq!(path("L1 1").0, []);
    }

    #[test]
    fn arcs_go_the_right_way_around() {
        // From the left end of a circle to its top, by each of the four ways.
        for (flags, box_of) in [
            ("0 1", [0.0, 0.0, 10.0, 10.0]),
            ("0 0", [0.0, 0.0, 10.0, 10.0]),
            ("1 1", [-10.0, -10.0, 10.0, 10.0]),
            ("1 0", [0.0, 0.0, 20.0, 20.0]),
        ] {
            let path = path(&format!("M0 10A10 10 0 {flags} 10 0"));
            let Rect { min, max } = path.bounds(&Transform::IDENTITY).unwrap();
            let found = [min.x, min.y, max.x, max.y];
            let near = found.iter().zip(box_of).all(|(a, b)| (a - b).abs() < 0.01);
            assert!(near, "{flags}: {found:?}");
        }
        // Radii too small grow to a half circle; flags need no separators.
        let bounds = path("M0 0a1 1 0 0110 0")
            .bounds(&Transform::IDENTITY)
            .unwrap();
        assert!((bounds.min.y + 5.0).abs() < 0.01, "{bounds:?}");
    }
}
