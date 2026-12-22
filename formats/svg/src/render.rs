//! Walks the tree and draws it.

use std::collections::HashMap;
use std::rc::Rc;

use primateria_core::{
    apply_orientation, DecodeContext, Error, FormatId, Image, ImageBuffer, Object, PixelFormat,
    Result,
};

use crate::dom::Node;
use crate::geometry::{p, Path, Rect, Segment, Transform, MAX_POINTS, P};
use crate::paint::{premultiply, Gradient, Line, Picture, Shader, Spread};
use crate::raster::{blend, Area, Layer, Mask, Raster, Rule};
use crate::stroke::{Dashes, Pen};
use crate::style::{Paint, Reference, Style};
use crate::values::{self, ratio, Length, Scan};

/// How far from the true curve lines may be, in pixels.
const TOLERANCE: f64 = 0.05;

/// Where drawing shows.
#[derive(Clone)]
struct Clip {
    area: Area,
    mask: Option<Rc<Mask>>,
}

/// Polygons in the image's pixels, and which points are inside them.
type Outline = (Vec<Vec<P>>, Rule);

struct Renderer<'n, 'c> {
    nodes: &'n [Node],
    ids: HashMap<&'n str, usize>,
    ctx: &'c DecodeContext<'c>,
    raster: Raster,
    layer: Layer,
    clip: Clip,
    /// The size of the innermost viewport, which percentages are of.
    view: P,
    /// The elements being drawn through a reference, so that none is drawn
    /// inside itself.
    used: Vec<usize>,
    depth: u32,
    /// The pixels of all layers and masks that exist.
    live: u64,
}

/// The size of the image in pixels, and how many of the root's units it shows.
fn size(root: &Node) -> (P, P) {
    let length = |name: &str| match root.value(name).and_then(Length::parse) {
        Some(Length::Percent(_)) | None => None,
        Some(length) => Some(length.px(16.0, 0.0)).filter(|&px| px > 0.0),
    };
    let shape = view_box(root).map(|rect| (rect.width(), rect.height()));
    let shape = shape.filter(|&(width, height)| width > 0.0 && height > 0.0);
    let whole = match (length("width"), length("height"), shape) {
        (Some(width), Some(height), _) => p(width, height),
        (Some(width), None, Some((w, h))) => p(width, width * h / w),
        (None, Some(height), Some((w, h))) => p(height * w / h, height),
        (None, None, Some((w, h))) => p(w, h),
        // What CSS gives an image that says nothing of its size.
        (width, height, None) => p(width.unwrap_or(300.0), height.unwrap_or(150.0)),
    };
    (p(whole.x.round().max(1.0), whole.y.round().max(1.0)), whole)
}

pub(crate) fn render(nodes: &mut [Node], ctx: &DecodeContext) -> Result<Image> {
    let limits = ctx.limits();
    let (pixels, whole) = size(&nodes[0]);
    // `as` caps what is too large, which is then an error.
    let (width, height) = (pixels.x as u32, pixels.y as u32);
    limits.check_dimensions(width, height)?;
    let count = u64::from(width) * u64::from(height);
    // Enough to cover a small image a thousand times over, and the largest 18.
    let most = (count * 1024).min(limits.max_pixels.saturating_mul(16));
    let most = most.saturating_add(limits.max_pixels.saturating_mul(2));
    let mut raster = Raster::new(most);
    crate::css::cascade(nodes, &mut raster.work, most)?;
    let nodes = &*nodes;
    if nodes.iter().any(|node| node.name == "script") {
        return Err(Error::UnsupportedFeature("svg: script"));
    }
    let mut ids = HashMap::new();
    for (at, node) in nodes.iter().enumerate() {
        if let Some(id) = node.attr("id") {
            ids.entry(id).or_insert(at);
        }
    }
    let area = Area {
        x0: 0,
        y0: 0,
        x1: width as usize,
        y1: height as usize,
    };
    let mut renderer = Renderer {
        nodes,
        ids,
        ctx,
        raster,
        layer: Layer::new(area),
        clip: Clip { area, mask: None },
        view: whole,
        used: Vec::new(),
        depth: 0,
        live: 0,
    };
    let scale = Transform::scale(pixels.x / whole.x, pixels.y / whole.y);
    renderer.element(0, &Style::default(), &scale)?;
    let data = renderer.layer.into_rgba();
    Ok(Image::new(ImageBuffer::rgba8(width, height, data)?))
}

fn view_box(node: &Node) -> Option<Rect> {
    let mut scan = Scan::new(node.attr("viewBox")?);
    let mut next = || scan.number();
    let (x, y, width, height) = (next()?, next()?, next()?, next()?);
    (width >= 0.0 && height >= 0.0).then(|| Rect::new(x, y, width, height))
}

/// Puts `inner` into a box of `size` at 0, 0 as `preserveAspectRatio` says.
fn fit(inner: Rect, size: P, aspect: Option<&str>) -> Transform {
    let aspect = aspect.unwrap_or("").trim();
    let mut scale = p(size.x / inner.width(), size.y / inner.height());
    if !aspect.starts_with("none") {
        let both = if aspect.ends_with("slice") {
            scale.x.max(scale.y)
        } else {
            scale.x.min(scale.y)
        };
        scale = p(both, both);
    }
    let share = |min: &str, max: &str| match (aspect.contains(min), aspect.contains(max)) {
        (true, _) => 0.0,
        (_, true) => 1.0,
        _ => 0.5,
    };
    Transform::translate(
        (size.x - inner.width() * scale.x) * share("xMin", "xMax"),
        (size.y - inner.height() * scale.y) * share("YMin", "YMax"),
    )
    .then(&Transform::scale(scale.x, scale.y))
    .then(&Transform::translate(-inner.min.x, -inner.min.y))
}

/// The pixels that `rect` touches.
fn outward(rect: Rect) -> Area {
    // `as` makes 0 of what is negative or not a number.
    Area {
        x0: rect.min.x.floor() as usize,
        y0: rect.min.y.floor() as usize,
        x1: rect.max.x.ceil() as usize,
        y1: rect.max.y.ceil() as usize,
    }
}

impl<'n> Renderer<'n, '_> {
    fn spend(&mut self, work: u64) -> Result<()> {
        self.raster.work += work;
        if self.raster.work > self.raster.most {
            return Err(Error::LimitExceeded("svg: work"));
        }
        Ok(())
    }

    /// Makes room for `area`, until the element that asked is done.
    fn reserve(&mut self, area: Area) -> Result<()> {
        self.live += area.pixels() as u64;
        if self.live > self.ctx.limits().max_pixels.saturating_mul(2) {
            return Err(Error::LimitExceeded("pixels"));
        }
        self.spend(area.pixels() as u64 / 4)
    }

    /// The element that `reference` names, if it is a `name`.
    fn find(&self, reference: &Reference, name: &str) -> Option<usize> {
        let Reference::Id(id) = reference else {
            return None;
        };
        let at = *self.ids.get(id.as_str())?;
        (self.nodes[at].name == name && !self.used.contains(&at)).then_some(at)
    }

    /// Draws the element and what is in it.
    fn element(&mut self, at: usize, parent: &Style, outer: &Transform) -> Result<()> {
        let node = &self.nodes[at];
        let known = matches!(
            node.name.as_str(),
            "svg" | "g" | "a" | "switch" | "use" | "image" | "text" | "foreignObject"
        );
        if !known && !is_shape(node) {
            return Ok(());
        }
        self.spend(node.attrs.len() as u64 * 8 + 32)?;
        let style = Style::of(node, parent, self.view);
        if !style.shown {
            return Ok(());
        }
        let transform = outer.then(&style.transform);
        self.depth += 1;
        self.ctx.limits().check_data_depth(self.depth)?;
        let (clip, live) = (self.clip.clone(), self.live);
        self.effects(at, &style, &transform)?;
        (self.clip, self.live) = (clip, live);
        self.depth -= 1;
        Ok(())
    }

    fn effects(&mut self, at: usize, style: &Style, transform: &Transform) -> Result<()> {
        if style.blended {
            return Err(Error::UnsupportedFeature("svg: blend mode"));
        }
        if let Some(filter) = &style.filter {
            if *filter == Reference::Function || self.find(filter, "filter").is_some() {
                return Err(Error::UnsupportedFeature("svg: filter"));
            }
        }
        if at == 0 {
            if let Some(color) = style.resolve(&style.background) {
                let color = premultiply(color, 1.0);
                for pixel in &mut self.layer.data {
                    blend(pixel, color, 1.0);
                }
            }
        }
        match &style.clip_path {
            Some(Reference::Function) => {
                return Err(Error::UnsupportedFeature("svg: CSS clip-path shape"));
            }
            Some(reference) => {
                if let Some(clip) = self.find(reference, "clipPath") {
                    self.clip_path(clip, at, style, transform)?;
                }
            }
            None => {}
        }
        let mask = style.mask.as_ref().and_then(|mask| self.find(mask, "mask"));
        let node = &self.nodes[at];
        // A shape painted once needs no layer to be see-through.
        let once = is_shape(node) && (style.fill == Paint::None || style.stroke == Paint::None);
        if mask.is_none() && (style.opacity == 1.0 || once) {
            return self.content(at, style, transform, style.opacity);
        }
        let Some(extent) = self.extent(at, style, transform, true)? else {
            return Ok(());
        };
        let area = self.clip.area.intersect(&outward(extent));
        if area.pixels() == 0 || style.opacity == 0.0 {
            return Ok(());
        }
        let mask = match mask {
            Some(mask) => Some(self.mask(mask, at, style, transform, area)?),
            None => None,
        };
        self.reserve(area)?;
        let below = std::mem::replace(&mut self.layer, Layer::new(area));
        let clip = std::mem::replace(&mut self.clip, Clip { area, mask: None });
        self.content(at, style, transform, 1.0)?;
        let mut layer = std::mem::replace(&mut self.layer, below);
        self.spend(area.pixels() as u64)?;
        for y in area.y0..area.y1 {
            let source = layer.row_mut(y, area.x0);
            let clips = [clip.mask.as_deref(), mask.as_ref()];
            let clips = clips.map(|mask| mask.map(|mask| mask.row(y, area.x0)));
            let pixels = self.layer.row_mut(y, area.x0).iter_mut().zip(source);
            for (x, (pixel, source)) in pixels.enumerate() {
                if source[3] != 0 {
                    let parts = clips.iter().flatten();
                    let part = parts.fold(style.opacity as f32, |part, row| {
                        part * f32::from(row[x]) / 255.0
                    });
                    blend(pixel, source.map(|c| f32::from(c) / 255.0), part);
                }
            }
        }
        Ok(())
    }

    fn content(
        &mut self,
        at: usize,
        style: &Style,
        transform: &Transform,
        opacity: f64,
    ) -> Result<()> {
        let node = &self.nodes[at];
        match node.name.as_str() {
            "g" | "a" => self.children(at, style, transform),
            "switch" => match self.switched(at) {
                Some(child) => self.element(child, style, transform),
                None => Ok(()),
            },
            "svg" => self.viewport(at, style, transform, [None; 2]),
            "use" => {
                let Some((target, transform)) = self.target(at, style, transform) else {
                    return Ok(());
                };
                self.used.push(target);
                let size = ["width", "height"].map(|name| node.value(name).and_then(Length::parse));
                match self.nodes[target].name.as_str() {
                    // These are not drawn where they are, so `element` skips
                    // `symbol`, and the size on `use` is theirs.
                    "symbol" | "svg" => {
                        let inner = Style::of(&self.nodes[target], style, self.view);
                        if inner.shown {
                            let (clip, transform) =
                                (self.clip.clone(), transform.then(&inner.transform));
                            self.viewport(target, &inner, &transform, size)?;
                            self.clip = clip;
                        }
                    }
                    _ => self.element(target, style, &transform)?,
                }
                self.used.pop();
                Ok(())
            }
            "image" => self.image(at, style, transform, opacity),
            "text" => match self.has_text(at) {
                true => Err(Error::UnsupportedFeature("svg: text")),
                false => Ok(()),
            },
            "foreignObject" => Err(Error::UnsupportedFeature("svg: embedded HTML")),
            _ => self.shape(at, style, transform, opacity),
        }
    }

    fn children(&mut self, at: usize, style: &Style, transform: &Transform) -> Result<()> {
        let nodes = self.nodes;
        for &child in &nodes[at].children {
            self.element(child, style, transform)?;
        }
        Ok(())
    }

    /// The first child of a `switch` that needs no extension and is in English
    /// or no language in particular.
    fn switched(&self, at: usize) -> Option<usize> {
        let mut children = self.nodes[at].children.iter().copied();
        children.find(|&child| {
            let node = &self.nodes[child];
            let language = node.attr("systemLanguage");
            node.attr("requiredExtensions").is_none()
                && language.is_none_or(|all| all.split(',').any(|one| one.trim().starts_with("en")))
        })
    }

    fn has_text(&self, at: usize) -> bool {
        let node = &self.nodes[at];
        !node.text.trim().is_empty() || node.children.iter().any(|&child| self.has_text(child))
    }

    /// What a `use` draws, and where.
    fn target(
        &self,
        at: usize,
        style: &Style,
        transform: &Transform,
    ) -> Option<(usize, Transform)> {
        let node = &self.nodes[at];
        let target = *self.ids.get(node.attr("href")?.trim().strip_prefix('#')?)?;
        let mut up = Some(at);
        while let Some(parent) = up {
            if parent == target {
                return None;
            }
            up = self.nodes[parent].parent;
        }
        if self.used.contains(&target) {
            return None;
        }
        let x = self.length(node, "x", style, self.view.x);
        let y = self.length(node, "y", style, self.view.y);
        Some((target, transform.then(&Transform::translate(x, y))))
    }

    /// A length attribute in pixels, 0 if it is not there.
    fn length(&self, node: &Node, name: &str, style: &Style, whole: f64) -> f64 {
        let length = node.value(name).and_then(Length::parse);
        length.map_or(0.0, |length| length.px(style.font_size, whole))
    }

    /// Where the contents of an `svg` or `symbol` go, and the box they are in.
    fn placed(
        &self,
        at: usize,
        style: &Style,
        transform: &Transform,
        size: [Option<Length>; 2],
    ) -> Option<(Rect, Transform, P)> {
        let node = &self.nodes[at];
        let side = |i: usize, name: &str, whole: f64| {
            let length = size[i].or_else(|| node.value(name).and_then(Length::parse));
            length.map_or(whole, |length| length.px(style.font_size, whole))
        };
        let rect = if at == 0 && size == [None; 2] {
            Rect::new(0.0, 0.0, self.view.x, self.view.y)
        } else {
            Rect::new(
                self.length(node, "x", style, self.view.x),
                self.length(node, "y", style, self.view.y),
                side(0, "width", self.view.x),
                side(1, "height", self.view.y),
            )
        };
        let inner = transform.then(&Transform::translate(rect.min.x, rect.min.y));
        let whole = p(rect.width(), rect.height());
        if !(whole.x > 0.0 && whole.y > 0.0) {
            return None;
        }
        match view_box(node) {
            None => Some((rect, inner, whole)),
            Some(inside) if inside.width() > 0.0 && inside.height() > 0.0 => {
                let fitted = fit(inside, whole, node.attr("preserveAspectRatio"));
                let view = p(inside.width(), inside.height());
                Some((rect, inner.then(&fitted), view))
            }
            Some(_) => None,
        }
    }

    fn viewport(
        &mut self,
        at: usize,
        style: &Style,
        transform: &Transform,
        size: [Option<Length>; 2],
    ) -> Result<()> {
        let Some((rect, inner, view)) = self.placed(at, style, transform, size) else {
            return Ok(());
        };
        if at != 0 && !style.overflows {
            let corners = rect.corners().map(|corner| transform.apply(corner));
            self.clip_to(&[(vec![corners.to_vec()], Rule::NonZero)])?;
        }
        let outer = std::mem::replace(&mut self.view, view);
        self.children(at, style, &inner)?;
        self.view = outer;
        Ok(())
    }

    /// The box around what the element draws, under `transform`, its own
    /// included: with its strokes, or as `objectBoundingBox` means it.
    fn extent(
        &mut self,
        at: usize,
        style: &Style,
        transform: &Transform,
        strokes: bool,
    ) -> Result<Option<Rect>> {
        let nodes = self.nodes;
        let node = &nodes[at];
        self.spend(node.attrs.len() as u64 * 8 + 32)?;
        self.depth += 1;
        self.ctx.limits().check_data_depth(self.depth)?;
        let mut inside: Vec<(usize, Transform)> = Vec::new();
        let mut view = self.view;
        let mut found = None;
        match node.name.as_str() {
            "g" | "a" => inside.extend(node.children.iter().map(|&child| (child, *transform))),
            "switch" => inside.extend(self.switched(at).map(|child| (child, *transform))),
            "svg" | "symbol" => {
                if let Some((_, inner, size)) = self.placed(at, style, transform, [None; 2]) {
                    view = size;
                    inside.extend(node.children.iter().map(|&child| (child, inner)));
                }
            }
            "use" => inside.extend(self.target(at, style, transform)),
            "image" => {
                let side = |name, whole| self.length(node, name, style, whole);
                let rect = Rect::new(
                    side("x", self.view.x),
                    side("y", self.view.y),
                    side("width", self.view.x),
                    side("height", self.view.y),
                );
                // One that takes the picture's size could be anywhere.
                let unknown = ["width", "height"].map(|name| node.value(name).is_none());
                found = if strokes && unknown.contains(&true) {
                    Some(Rect::new(0.0, 0.0, f64::MAX, f64::MAX))
                } else {
                    Rect::around(rect.corners().map(|corner| transform.apply(corner)))
                };
            }
            _ => {
                let path = self.path(node, style);
                self.spend(path.0.len() as u64)?;
                found = path.bounds(transform);
                if let (Some(rect), true) = (&mut found, strokes && style.stroke != Paint::None) {
                    let scale = if style.fixed_stroke {
                        1.0
                    } else {
                        transform.stretch()
                    };
                    let reach = style.stroke_width * scale * style.miter_limit.max(1.5);
                    rect.min = rect.min - p(reach, reach);
                    rect.max = rect.max + p(reach, reach);
                }
            }
        }
        let outer = std::mem::replace(&mut self.view, view);
        for (child, transform) in inside {
            let used = node.name == "use";
            let node = &nodes[child];
            if !(is_shape(node)
                || matches!(
                    node.name.as_str(),
                    "svg" | "g" | "a" | "switch" | "use" | "image"
                )
                || used && node.name == "symbol")
            {
                continue;
            }
            let inner = Style::of(node, style, self.view);
            if !inner.shown {
                continue;
            }
            if used {
                self.used.push(child);
            }
            let transform = transform.then(&inner.transform);
            if let Some(rect) = self.extent(child, &inner, &transform, strokes)? {
                let both = found
                    .into_iter()
                    .flat_map(|found: Rect| [found.min, found.max]);
                found = Rect::around(both.chain([rect.min, rect.max]));
            }
            if used {
                self.used.pop();
            }
        }
        self.view = outer;
        self.depth -= 1;
        Ok(found)
    }

    /// Shows only what is also inside `outlines`.
    fn clip_to(&mut self, outlines: &[Outline]) -> Result<()> {
        let points = outlines.iter().flat_map(|(polygons, _)| polygons).flatten();
        let area = match Rect::around(points.copied()) {
            Some(rect) => self.clip.area.intersect(&outward(rect)),
            None => Area::default(),
        };
        self.reserve(area)?;
        let mut mask = Mask::new(area);
        for (polygons, rule) in outlines {
            self.raster.cover(polygons, *rule, area, |y, x, row| {
                for (part, covered) in mask.row_mut(y, x).iter_mut().zip(row) {
                    let rest = 255.0 - f32::from(*part);
                    *part = (f32::from(*part) + rest * covered + 0.5) as u8;
                }
            });
            self.spend(0)?;
        }
        if let Some(outer) = &self.clip.mask {
            for y in area.y0..area.y1 {
                let outer = outer.row(y, area.x0);
                for (part, outer) in mask.row_mut(y, area.x0).iter_mut().zip(outer) {
                    *part = ((u32::from(*part) * u32::from(*outer) + 127) / 255) as u8;
                }
            }
        }
        let all = mask.data.iter().all(|&part| part == 255);
        self.clip = Clip {
            area,
            mask: (!all).then(|| Rc::new(mask)),
        };
        Ok(())
    }

    /// Shows only what is also inside the `clipPath` at `clip`.
    fn clip_path(
        &mut self,
        clip: usize,
        at: usize,
        style: &Style,
        transform: &Transform,
    ) -> Result<()> {
        let nodes = self.nodes;
        let node = &nodes[clip];
        let inner = Style::of(node, &Style::default(), self.view);
        let mut inside = transform.then(&inner.transform);
        if node.attr("clipPathUnits") == Some("objectBoundingBox") {
            let extent = self.extent(at, style, &Transform::IDENTITY, false)?;
            let extent = extent.unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
            inside = inside.then(&extent.of_unit());
        }
        self.used.push(clip);
        if let Some(outer) = &inner.clip_path {
            if let Some(outer) = self.find(outer, "clipPath") {
                self.clip_path(outer, at, style, transform)?;
            }
        }
        let mut outlines = Vec::new();
        for &child in &node.children {
            self.clip_shape(child, &inner, &inside, &mut outlines)?;
        }
        self.used.pop();
        self.clip_to(&outlines)
    }

    fn clip_shape(
        &mut self,
        at: usize,
        parent: &Style,
        transform: &Transform,
        out: &mut Vec<Outline>,
    ) -> Result<()> {
        let node = &self.nodes[at];
        if !is_shape(node) && !matches!(node.name.as_str(), "use" | "text") {
            return Ok(());
        }
        let style = Style::of(node, parent, self.view);
        if !style.shown || !style.visible {
            return Ok(());
        }
        if style.clip_path.is_some() {
            return Err(Error::UnsupportedFeature(
                "svg: clip-path on part of a clipPath",
            ));
        }
        let transform = transform.then(&style.transform);
        match node.name.as_str() {
            "text" => Err(Error::UnsupportedFeature("svg: text")),
            "use" => match self.target(at, &style, &transform) {
                // Only a shape can be used here, so this goes no deeper.
                Some((target, transform)) if is_shape(&self.nodes[target]) => {
                    self.clip_shape(target, &style, &transform, out)
                }
                _ => Ok(()),
            },
            _ => {
                let path = self.path(node, &style);
                out.push((self.filled(&path, &transform)?, style.clip_rule));
                Ok(())
            }
        }
    }

    /// How much the `mask` element at `mask` shows of each pixel of `area`.
    fn mask(
        &mut self,
        mask: usize,
        at: usize,
        style: &Style,
        transform: &Transform,
        area: Area,
    ) -> Result<Mask> {
        let node = &self.nodes[mask];
        let inner = Style::of(node, &Style::default(), self.view);
        if inner.mask.is_some() || inner.clip_path.is_some() {
            return Err(Error::UnsupportedFeature("svg: mask of a mask"));
        }
        let extent = self.extent(at, style, &Transform::IDENTITY, false)?;
        let extent = extent.unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
        let of_box =
            |name: &str, default: &str| node.attr(name).unwrap_or(default) == "objectBoundingBox";
        let boxed = of_box("maskUnits", "objectBoundingBox");
        let side = |name: &str, default: f64, whole: f64| {
            let length = node.value(name).and_then(Length::parse);
            let whole = if boxed { 1.0 } else { whole };
            length
                .unwrap_or(Length::Percent(default))
                .px(inner.font_size, whole)
        };
        let region = Rect::new(
            side("x", -0.1, self.view.x),
            side("y", -0.1, self.view.y),
            side("width", 1.2, self.view.x),
            side("height", 1.2, self.view.y),
        );
        let unit = extent.of_unit();
        let place = if boxed {
            transform.then(&unit)
        } else {
            *transform
        };
        let content = match of_box("maskContentUnits", "userSpaceOnUse") {
            true => transform.then(&unit),
            false => *transform,
        };
        self.reserve(area)?;
        self.reserve(area)?;
        let below = std::mem::replace(&mut self.layer, Layer::new(area));
        let clip = std::mem::replace(&mut self.clip, Clip { area, mask: None });
        let corners = region.corners().map(|corner| place.apply(corner));
        self.clip_to(&[(vec![corners.to_vec()], Rule::NonZero)])?;
        self.used.push(mask);
        self.children(mask, &inner, &content)?;
        self.used.pop();
        self.clip = clip;
        let layer = std::mem::replace(&mut self.layer, below);
        self.spend(area.pixels() as u64)?;
        let mut out = Mask::new(area);
        for (part, [r, g, b, a]) in out.data.iter_mut().zip(layer.data) {
            *part = if inner.alpha_mask {
                a
            } else {
                let [r, g, b] = [r, g, b].map(f32::from);
                (0.2126 * r + 0.7152 * g + 0.0722 * b + 0.5) as u8
            };
        }
        Ok(out)
    }

    /// The outline of a shape in its own coordinates; empty when it has none.
    fn path(&self, node: &Node, style: &Style) -> Path {
        let view = self.view;
        let diagonal = view.len() / std::f64::consts::SQRT_2;
        let side = |name: &str, whole: f64| self.length(node, name, style, whole);
        // A radius that is not given is the same as the other one.
        let radii = || {
            let one = |name: &str, whole: f64| {
                let length = node.value(name).and_then(Length::parse)?;
                Some(length.px(style.font_size, whole)).filter(|&length| length >= 0.0)
            };
            let (x, y) = (one("rx", view.x), one("ry", view.y));
            p(x.or(y).unwrap_or(0.0), y.or(x).unwrap_or(0.0))
        };
        let turn = std::f64::consts::TAU;
        let ellipse = |center: P, radii: P| {
            if radii.x <= 0.0 || radii.y <= 0.0 {
                return Path::default();
            }
            let mut path = Path(vec![Segment::Move(center + p(radii.x, 0.0))]);
            path.arc(center, radii, 0.0, 0.0, turn);
            path.0.push(Segment::Close);
            path
        };
        match node.name.as_str() {
            "path" => values::path(node.attr("d").unwrap_or("")),
            "rect" => {
                let rect = Rect::new(
                    side("x", view.x),
                    side("y", view.y),
                    side("width", view.x),
                    side("height", view.y),
                );
                if rect.width() <= 0.0 || rect.height() <= 0.0 {
                    return Path::default();
                }
                let radii = radii();
                let (rx, ry) = (
                    radii.x.min(rect.width() / 2.0),
                    radii.y.min(rect.height() / 2.0),
                );
                if rx == 0.0 || ry == 0.0 {
                    return Path::rect(rect);
                }
                let (min, max) = (rect.min + p(rx, ry), rect.max - p(rx, ry));
                let mut path = Path(vec![Segment::Move(p(min.x, rect.min.y))]);
                let corners = [
                    (p(max.x, min.y), p(0.0, -ry)),
                    (max, p(rx, 0.0)),
                    (p(min.x, max.y), p(0.0, ry)),
                    (min, p(-rx, 0.0)),
                ];
                for (i, (center, start)) in corners.into_iter().enumerate() {
                    path.0.push(Segment::Line(center + start));
                    path.arc(
                        center,
                        p(rx, ry),
                        0.0,
                        turn * (i as f64 - 1.0) / 4.0,
                        turn / 4.0,
                    );
                }
                path.0.push(Segment::Close);
                path
            }
            "circle" => {
                let r = side("r", diagonal);
                ellipse(p(side("cx", view.x), side("cy", view.y)), p(r, r))
            }
            "ellipse" => ellipse(p(side("cx", view.x), side("cy", view.y)), radii()),
            "line" => Path(vec![
                Segment::Move(p(side("x1", view.x), side("y1", view.y))),
                Segment::Line(p(side("x2", view.x), side("y2", view.y))),
            ]),
            _ => {
                let mut scan = Scan::new(node.attr("points").unwrap_or(""));
                let points = std::iter::from_fn(|| Some(p(scan.number()?, scan.number()?)));
                let mut path = Path(points.map(Segment::Line).collect());
                if let Some(first) = path.0.first_mut() {
                    if let Segment::Line(at) = *first {
                        *first = Segment::Move(at);
                    }
                    if node.name == "polygon" {
                        path.0.push(Segment::Close);
                    }
                }
                path
            }
        }
    }

    fn filled(&mut self, path: &Path, transform: &Transform) -> Result<Vec<Vec<P>>> {
        let lines = path.flatten(transform, TOLERANCE, f64::INFINITY)?;
        self.spend(path.0.len() as u64)?;
        let points = |line: crate::geometry::Polyline| {
            line.points
                .into_iter()
                .map(|(at, _)| at)
                .collect::<Vec<P>>()
        };
        Ok(lines.into_iter().map(points).collect())
    }

    fn stroked(
        &mut self,
        node: &Node,
        path: &Path,
        style: &Style,
        transform: &Transform,
    ) -> Result<Vec<Vec<P>>> {
        let (before, after) = match style.fixed_stroke {
            true => (*transform, Transform::IDENTITY),
            false => (Transform::IDENTITY, *transform),
        };
        let stretch = after.stretch();
        let reach = style.stroke_width / 2.0;
        if !(stretch > 0.0 && reach > 0.0) {
            return Ok(Vec::new());
        }
        let bend = (1.0 - TOLERANCE / (reach * stretch)).max(0.0).acos() * 2.0;
        let step = bend.clamp(0.02, 0.8);
        // Closer than `step`, as the ends of a curve are cut across its last line.
        let mut lines = path.flatten(&before, TOLERANCE / stretch, step.min(0.1))?;
        self.spend(path.0.len() as u64)?;
        if style.dashes.iter().sum::<f64>() > 0.0 {
            let mut lengths = style.dashes.clone();
            let mut offset = style.dash_offset;
            let whole = node.value("pathLength").and_then(ratio);
            if let Some(whole) = whole.filter(|&whole| whole > 0.0) {
                let scale = lines.iter().map(|line| line.length()).sum::<f64>() / whole;
                lengths.iter_mut().for_each(|length| *length *= scale);
                offset *= scale;
            }
            let dashes = Dashes {
                lengths: &lengths,
                offset,
            };
            let mut cut = Vec::new();
            for line in &lines {
                let most = MAX_POINTS.saturating_sub(cut.len()) as f64;
                let dashed = dashes.cut(line, most);
                cut.extend(dashed.ok_or(Error::LimitExceeded("svg: points"))?);
            }
            lines = cut;
        }
        let pen = Pen {
            reach,
            cap: style.cap,
            join: style.join,
            miter_limit: style.miter_limit,
            step,
        };
        let mut out = pen.outline(&lines)?;
        for point in out.iter_mut().flatten() {
            *point = after.apply(*point);
        }
        Ok(out)
    }

    fn shape(
        &mut self,
        at: usize,
        style: &Style,
        transform: &Transform,
        opacity: f64,
    ) -> Result<()> {
        let node = &self.nodes[at];
        if !style.visible {
            return Ok(());
        }
        if style.markers.contains(&true)
            && matches!(node.name.as_str(), "path" | "line" | "polyline" | "polygon")
        {
            return Err(Error::UnsupportedFeature("svg: marker"));
        }
        let path = self.path(node, style);
        for strokes in [style.stroke_first, !style.stroke_first] {
            let (paint, part) = match strokes {
                true => (&style.stroke, style.stroke_opacity),
                false => (&style.fill, style.fill_opacity),
            };
            let Some(shader) = self.shader(paint, style, &path, transform, part * opacity)? else {
                continue;
            };
            let outline = match strokes {
                true => (self.stroked(node, &path, style, transform)?, Rule::NonZero),
                false => (self.filled(&path, transform)?, style.fill_rule),
            };
            self.fill(&outline, &shader)?;
        }
        Ok(())
    }

    fn fill(&mut self, (polygons, rule): &Outline, shader: &Shader) -> Result<()> {
        let points = polygons.iter().flatten().copied();
        let Some(extent) = Rect::around(points) else {
            return Ok(());
        };
        let area = self.clip.area.intersect(&outward(extent));
        let (layer, mask) = (&mut self.layer, self.clip.mask.as_deref());
        // A gradient takes longer than a colour; a picture has paid already.
        let each = if matches!(shader, Shader::Gradient(_)) {
            4
        } else {
            0
        };
        let mut more = 0;
        self.raster.cover(polygons, *rule, area, |y, x, row| {
            more += row.len() as u64 * each;
            let mask = mask.map(|mask| mask.row(y, x));
            let pixels = layer.row_mut(y, x).iter_mut().zip(row);
            for (i, (pixel, &covered)) in pixels.enumerate() {
                let covered = match mask {
                    Some(mask) => covered * f32::from(mask[i]) / 255.0,
                    None => covered,
                };
                if covered > 0.0 {
                    blend(pixel, shader.at(x + i, y), covered);
                }
            }
        });
        self.spend(more)
    }

    /// What `paint` is on the shape of `path`; `None` when it leaves nothing.
    fn shader(
        &mut self,
        paint: &Paint,
        style: &Style,
        path: &Path,
        transform: &Transform,
        opacity: f64,
    ) -> Result<Option<Shader>> {
        let solid = |paint: &Paint| {
            let color = style.resolve(paint)?;
            Some(Shader::Solid(premultiply(color, opacity)))
        };
        let Paint::Server(id, instead) = paint else {
            return Ok(solid(paint));
        };
        let server = self.ids.get(id.as_str()).copied();
        let server = server.map(|at| (at, self.nodes[at].name.as_str()));
        let (at, radial) = match server {
            Some((at, "linearGradient")) => (at, false),
            Some((at, "radialGradient")) => (at, true),
            Some((_, "pattern")) => return Err(Error::UnsupportedFeature("svg: pattern")),
            _ => return Ok(solid(instead)),
        };
        // An attribute that is not there is taken from the gradient it links to.
        let mut chain = vec![at];
        while let Some(href) = self.nodes[chain[chain.len() - 1]].attr("href") {
            let next = href
                .trim()
                .strip_prefix('#')
                .and_then(|id| self.ids.get(id));
            match next {
                Some(&next) if !chain.contains(&next) && chain.len() < 32 => chain.push(next),
                _ => break,
            }
        }
        let attr = |name: &str| chain.iter().find_map(|&at| self.nodes[at].value(name));
        let is_stop = |&&child: &&usize| self.nodes[child].name == "stop";
        let stops = chain.iter().map(|&at| &self.nodes[at].children);
        let stops = stops.map(|children| children.iter().filter(is_stop).collect::<Vec<_>>());
        let Some(from) = stops.into_iter().find(|stops| !stops.is_empty()) else {
            return Ok(None);
        };
        let mut stops: Vec<(f64, values::Color)> = Vec::with_capacity(from.len());
        for &stop in from {
            let node = &self.nodes[stop];
            let inner = Style::of(node, &Style::default(), self.view);
            let offset = node.value("offset").and_then(ratio).unwrap_or(0.0);
            let before = stops.last().map_or(0.0, |&(before, _)| before);
            let [r, g, b, a] = inner.resolve(&inner.stop_color).unwrap_or([0.0; 4]);
            let color = [r, g, b, a * inner.stop_opacity as f32];
            stops.push((offset.clamp(before, 1.0), color));
        }
        let boxed = attr("gradientUnits") != Some("userSpaceOnUse");
        let mut place = *transform;
        if boxed {
            let extent = path.bounds(&Transform::IDENTITY);
            let extent = extent.filter(|rect| rect.width() > 0.0 && rect.height() > 0.0);
            let Some(extent) = extent else {
                return Ok(solid(instead));
            };
            place = place.then(&extent.of_unit());
        }
        if let Some(own) = attr("gradientTransform").and_then(values::transform) {
            place = place.then(&own);
        }
        let whole = if boxed { p(1.0, 1.0) } else { self.view };
        let diagonal = whole.len() / std::f64::consts::SQRT_2;
        let side = |name: &str, whole: f64| {
            let length = attr(name).and_then(Length::parse);
            length.map(|length| length.px(style.font_size, whole))
        };
        let end = stops[stops.len() - 1].1;
        let line = if radial {
            let center = p(
                side("cx", whole.x).unwrap_or(whole.x / 2.0),
                side("cy", whole.y).unwrap_or(whole.y / 2.0),
            );
            let outer = side("r", diagonal).unwrap_or(diagonal / 2.0);
            let mut focus = p(
                side("fx", whole.x).unwrap_or(center.x),
                side("fy", whole.y).unwrap_or(center.y),
            );
            let inner = side("fr", diagonal).unwrap_or(0.0).max(0.0);
            // A focus outside the circle moves to its edge.
            let away = focus - center;
            if away.len() > outer {
                focus = center + away * (outer / away.len());
            }
            if outer <= 0.0 {
                return Ok(Some(Shader::Solid(premultiply(end, opacity))));
            }
            Line::Radial {
                focus,
                inner,
                center,
                outer,
            }
        } else {
            let from = p(
                side("x1", whole.x).unwrap_or(0.0),
                side("y1", whole.y).unwrap_or(0.0),
            );
            let to = p(
                side("x2", whole.x).unwrap_or(whole.x),
                side("y2", whole.y).unwrap_or(0.0),
            );
            let along = to - from;
            if along.dot(along) == 0.0 {
                return Ok(Some(Shader::Solid(premultiply(end, opacity))));
            }
            Line::Linear {
                from,
                along: along * (1.0 / along.dot(along)),
            }
        };
        Ok(place.inverse().map(|inverse| {
            Shader::Gradient(Gradient {
                stops,
                line,
                spread: match attr("spreadMethod") {
                    Some("reflect") => Spread::Reflect,
                    Some("repeat") => Spread::Repeat,
                    _ => Spread::Pad,
                },
                inverse,
                opacity,
            })
        }))
    }

    /// Draws a picture that is inside the file.
    fn image(
        &mut self,
        at: usize,
        style: &Style,
        transform: &Transform,
        opacity: f64,
    ) -> Result<()> {
        let node = &self.nodes[at];
        let href = node.attr("href").unwrap_or("").trim();
        if href.is_empty() || !style.visible {
            return Ok(());
        }
        let data = href
            .strip_prefix("data:")
            .and_then(|data| data.split_once(','));
        let Some((kind, data)) = data.filter(|(kind, _)| kind.ends_with(";base64")) else {
            return Err(Error::UnsupportedFeature("svg: linked image"));
        };
        self.spend(data.len() as u64)?;
        let data = base64(data).ok_or(Error::Corrupt("svg: image data"))?;
        let id = match data.as_slice() {
            [0x89, b'P', b'N', b'G', ..] => FormatId::Png,
            [0xFF, 0xD8, ..] => FormatId::Jpeg,
            [b'G', b'I', b'F', ..] => FormatId::Gif,
            [b'R', b'I', b'F', b'F', ..] => FormatId::Webp,
            [b'B', b'M', ..] => FormatId::Bmp,
            _ if kind.starts_with("image/svg") => FormatId::Svg,
            _ => return Err(Error::UnsupportedFeature("svg: image format")),
        };
        let Object::Image(picture) = self.ctx.decode_nested(id, &data)? else {
            return Err(Error::Corrupt("svg: image data"));
        };
        let picture = apply_orientation(picture)?.buffer;
        let picture = picture.to_format(PixelFormat::Rgba8)?.into_owned();
        self.spend(picture.pixel_count())?;
        let own = p(f64::from(picture.width), f64::from(picture.height));
        let side = |name: &str, whole: f64| {
            let length = node.value(name).and_then(Length::parse);
            length.map(|length| length.px(style.font_size, whole))
        };
        let size = match (side("width", self.view.x), side("height", self.view.y)) {
            (Some(width), Some(height)) => p(width, height),
            (Some(width), None) => p(width, width * own.y / own.x),
            (None, Some(height)) => p(height * own.x / own.y, height),
            (None, None) => own,
        };
        if !(size.x > 0.0 && size.y > 0.0) {
            return Ok(());
        }
        let corner = p(
            side("x", self.view.x).unwrap_or(0.0),
            side("y", self.view.y).unwrap_or(0.0),
        );
        let place = transform.then(&Transform::translate(corner.x, corner.y));
        let aspect = node.attr("preserveAspectRatio");
        let whole = Rect::new(0.0, 0.0, own.x, own.y);
        let inner = place.then(&fit(whole, size, aspect));
        let Some(inverse) = inner.inverse() else {
            return Ok(());
        };
        if aspect.is_some_and(|aspect| aspect.trim().ends_with("slice")) {
            let corners = Rect::new(0.0, 0.0, size.x, size.y).corners();
            let corners = corners.map(|corner| place.apply(corner)).to_vec();
            self.clip_to(&[(vec![corners], Rule::NonZero)])?;
        }
        let picture = Picture {
            width: picture.width as usize,
            height: picture.height as usize,
            data: picture.data,
            inverse,
            opacity,
        };
        let corners = whole.corners().map(|corner| inner.apply(corner)).to_vec();
        if let Some(extent) = Rect::around(corners.iter().copied()) {
            let area = self.clip.area.intersect(&outward(extent));
            let each = picture.footprint();
            self.spend((area.pixels() as f64 * (each.x + 1.0) * (each.y + 1.0)) as u64)?;
        }
        self.fill(&(vec![corners], Rule::NonZero), &Shader::Picture(picture))
    }
}

fn is_shape(node: &Node) -> bool {
    matches!(
        node.name.as_str(),
        "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon"
    )
}

/// `None` for a character that has no place in it. Spaces and line breaks do.
fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut held) = (0_u32, 0);
    for b in text.bytes() {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        held += 6;
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
        }
    }
    Some(out)
}
