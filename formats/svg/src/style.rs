//! The properties that apply to an element, inherited ones included.

use crate::dom::Node;
use crate::geometry::{Transform, P};
use crate::raster::Rule;
use crate::stroke::{Cap, Join};
use crate::values::{color, ratio, transform, Color, Length, Scan, BLACK};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Paint {
    None,
    Color(Color),
    /// The element's `color`.
    Current,
    /// The gradient with this id, or the paint after it if there is none.
    Server(String, Box<Paint>),
}

/// What `clip-path`, `mask` and `filter` name.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Reference {
    Id(String),
    /// A CSS function, such as `blur(2px)`.
    Function,
}

#[derive(Debug, Clone)]
pub(crate) struct Style {
    pub(crate) font_size: f64,
    pub(crate) color: Color,
    pub(crate) fill: Paint,
    pub(crate) fill_opacity: f64,
    pub(crate) fill_rule: Rule,
    pub(crate) clip_rule: Rule,
    pub(crate) stroke: Paint,
    pub(crate) stroke_opacity: f64,
    pub(crate) stroke_width: f64,
    pub(crate) cap: Cap,
    pub(crate) join: Join,
    pub(crate) miter_limit: f64,
    pub(crate) dashes: Vec<f64>,
    pub(crate) dash_offset: f64,
    pub(crate) visible: bool,
    pub(crate) stroke_first: bool,
    /// Has a `marker-start`, `marker-mid` or `marker-end`.
    pub(crate) markers: [bool; 3],

    // Not inherited.
    pub(crate) shown: bool,
    pub(crate) opacity: f64,
    pub(crate) transform: Transform,
    /// The stroke's width is in pixels of the image.
    pub(crate) fixed_stroke: bool,
    pub(crate) clip_path: Option<Reference>,
    pub(crate) mask: Option<Reference>,
    pub(crate) filter: Option<Reference>,
    pub(crate) blended: bool,
    pub(crate) overflows: bool,
    pub(crate) alpha_mask: bool,
    pub(crate) stop_color: Paint,
    pub(crate) stop_opacity: f64,
    pub(crate) background: Paint,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            font_size: 16.0,
            color: BLACK,
            fill: Paint::Color(BLACK),
            fill_opacity: 1.0,
            fill_rule: Rule::NonZero,
            clip_rule: Rule::NonZero,
            stroke: Paint::None,
            stroke_opacity: 1.0,
            stroke_width: 1.0,
            cap: Cap::Butt,
            join: Join::Miter,
            miter_limit: 4.0,
            dashes: Vec::new(),
            dash_offset: 0.0,
            visible: true,
            stroke_first: false,
            markers: [false; 3],
            shown: true,
            opacity: 1.0,
            transform: Transform::IDENTITY,
            fixed_stroke: false,
            clip_path: None,
            mask: None,
            filter: None,
            blended: false,
            overflows: false,
            alpha_mask: false,
            stop_color: Paint::Color(BLACK),
            stop_opacity: 1.0,
            background: Paint::None,
        }
    }
}

impl Style {
    /// The style of `node` inside an element of style `parent`, in a viewport
    /// of size `view`. A value that means nothing is ignored.
    pub(crate) fn of(node: &Node, parent: &Style, view: P) -> Style {
        let mut own = Style {
            shown: true,
            opacity: 1.0,
            transform: Transform::IDENTITY,
            fixed_stroke: false,
            clip_path: None,
            mask: None,
            filter: None,
            blended: false,
            overflows: false,
            alpha_mask: false,
            stop_color: Paint::Color(BLACK),
            stop_opacity: 1.0,
            background: Paint::None,
            ..parent.clone()
        };
        if let Some(size) = node.value("font-size").and_then(Length::parse) {
            own.font_size = size.px(parent.font_size, parent.font_size);
        }
        let font_size = own.font_size;
        let diagonal = view.len() / std::f64::consts::SQRT_2;
        let px = |length: Length| length.px(font_size, diagonal);
        let mut origin = None;
        for (name, value) in &node.attrs {
            let value = value.trim();
            own.set(name, value, parent, &px);
            if name == "transform-origin" {
                origin = origin_of(value, font_size, view);
            }
        }
        if let Some(P { x, y }) = origin {
            own.transform = Transform::translate(x, y)
                .then(&own.transform)
                .then(&Transform::translate(-x, -y));
        }
        own
    }

    /// Sets a property, if `name` is one of these.
    fn set(&mut self, name: &str, value: &str, parent: &Style, px: &impl Fn(Length) -> f64) {
        fn put<T>(to: &mut T, value: Option<T>) {
            if let Some(value) = value {
                *to = value;
            }
        }
        let inherit = value == "inherit";
        let part = || match inherit {
            true => None,
            false => ratio(value).map(|part| part.clamp(0.0, 1.0)),
        };
        let rule = |parent: Rule| match value {
            "evenodd" => Some(Rule::EvenOdd),
            "nonzero" => Some(Rule::NonZero),
            _ => inherit.then_some(parent),
        };
        let painted = |parent: &Paint| {
            if inherit {
                Some(parent.clone())
            } else {
                paint(value)
            }
        };
        let marked = value != "none" && !inherit;
        match name {
            "color" => put(&mut self.color, color(value)),
            "fill" => put(&mut self.fill, painted(&parent.fill)),
            "stroke" => put(&mut self.stroke, painted(&parent.stroke)),
            "stop-color" => put(&mut self.stop_color, painted(&parent.stop_color)),
            "fill-opacity" => put(&mut self.fill_opacity, part()),
            "stroke-opacity" => put(&mut self.stroke_opacity, part()),
            "stop-opacity" => put(&mut self.stop_opacity, part()),
            "opacity" if inherit => self.opacity = parent.opacity,
            "opacity" => put(&mut self.opacity, part()),
            "fill-rule" => put(&mut self.fill_rule, rule(parent.fill_rule)),
            "clip-rule" => put(&mut self.clip_rule, rule(parent.clip_rule)),
            "stroke-width" => {
                let width = Length::parse(value).map(px);
                put(&mut self.stroke_width, width.filter(|&width| width >= 0.0));
            }
            "stroke-linecap" => match value {
                "butt" => self.cap = Cap::Butt,
                "round" => self.cap = Cap::Round,
                "square" => self.cap = Cap::Square,
                _ => {}
            },
            "stroke-linejoin" => match value {
                "miter" | "miter-clip" | "arcs" => self.join = Join::Miter,
                "round" => self.join = Join::Round,
                "bevel" => self.join = Join::Bevel,
                _ => {}
            },
            "stroke-miterlimit" => {
                let limit = ratio(value).filter(|&limit| limit >= 1.0);
                put(&mut self.miter_limit, limit);
            }
            "stroke-dasharray" if value == "none" => self.dashes.clear(),
            "stroke-dasharray" if !inherit => {
                let mut scan = Scan::new(value);
                let lengths: Vec<f64> = std::iter::from_fn(|| scan.length()).map(px).collect();
                if scan.done() && lengths.iter().all(|&length| length >= 0.0) {
                    self.dashes = lengths;
                }
            }
            "stroke-dashoffset" => put(&mut self.dash_offset, Length::parse(value).map(px)),
            "visibility" => match value {
                "visible" => self.visible = true,
                "hidden" | "collapse" => self.visible = false,
                _ => {}
            },
            "paint-order" if !inherit => {
                let first = value
                    .split_ascii_whitespace()
                    .find(|word| *word != "markers");
                self.stroke_first = first == Some("stroke");
            }
            "marker" => self.markers = [marked; 3],
            "marker-start" => self.markers[0] = marked,
            "marker-mid" => self.markers[1] = marked,
            "marker-end" => self.markers[2] = marked,
            "display" => self.shown = value != "none",
            "transform" => put(&mut self.transform, transform(value)),
            "vector-effect" => self.fixed_stroke = value == "non-scaling-stroke",
            "clip-path" => self.clip_path = reference(value),
            "mask" => self.mask = reference(value),
            "filter" => self.filter = reference(value),
            "mix-blend-mode" => self.blended = value != "normal",
            "overflow" => self.overflows = matches!(value, "visible" | "auto"),
            "mask-type" => self.alpha_mask = value == "alpha",
            "background" | "background-color" => put(&mut self.background, paint(value)),
            _ => {}
        }
    }

    /// The colour of `paint`, if it is one.
    pub(crate) fn resolve(&self, paint: &Paint) -> Option<Color> {
        match paint {
            Paint::Color(color) => Some(*color),
            Paint::Current => Some(self.color),
            Paint::None | Paint::Server(..) => None,
        }
    }
}

/// The id in `url(#id)`, empty when it is in another file, and what follows.
fn url(value: &str) -> Option<(&str, &str)> {
    let (inside, after) = value.strip_prefix("url(")?.split_once(')')?;
    let inside = inside.trim().trim_matches(['"', '\'']);
    Some((inside.strip_prefix('#').unwrap_or(""), after.trim()))
}

fn paint(value: &str) -> Option<Paint> {
    if let Some((id, after)) = url(value) {
        let after = paint(after).unwrap_or(Paint::None);
        return Some(Paint::Server(id.to_owned(), Box::new(after)));
    }
    match value {
        "none" => Some(Paint::None),
        _ if value.eq_ignore_ascii_case("currentcolor") => Some(Paint::Current),
        _ => color(value).map(Paint::Color),
    }
}

fn reference(value: &str) -> Option<Reference> {
    match url(value) {
        Some((id, _)) => Some(Reference::Id(id.to_owned())),
        None => value.contains('(').then_some(Reference::Function),
    }
}

fn origin_of(value: &str, font_size: f64, view: P) -> Option<P> {
    let mut words = value.split_ascii_whitespace();
    let (first, second) = (words.next()?, words.next().unwrap_or("center"));
    let part = |word: &str, whole: f64| match word {
        "left" | "top" => Some(0.0),
        "center" => Some(whole / 2.0),
        "right" | "bottom" => Some(whole),
        _ => Length::parse(word).map(|length| length.px(font_size, whole)),
    };
    let (x, y) = match (first, second) {
        ("top" | "bottom", _) | (_, "left" | "right") => (second, first),
        _ => (first, second),
    };
    Some(P {
        x: part(x, view.x)?,
        y: part(y, view.y)?,
    })
}
