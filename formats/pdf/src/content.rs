//! Runs page content and collects the text it shows, line by line.

use std::collections::HashMap;
use std::rc::Rc;

use primateria_core::{Error, Limits, Result};

use crate::file::File;
use crate::font::{Font, Style};
use crate::object::{is_space, Dict, Lexer, Obj, Token};
use crate::tags::Tags;

/// Forms inside forms, saved graphics states and marked content go this deep.
const MAX_NESTING: usize = 512;
const MAX_FORMS: u32 = 24;
/// Gaps between glyphs wider than this, in ems, are spaces.
const SPACE: f64 = 0.15;
/// Gaps wider than this separate the columns of a row.
const COLUMN: f64 = 1.5;
/// Gaps wider than this, with no space in them, may be between two cells of a table.
pub(crate) const GUTTER: f64 = 0.4;
/// A filled shape no thicker than this is a line, in points.
const THIN: f64 = 3.0;
/// A page, or a shape, with more straight lines than this is a drawing.
const MAX_RULES: usize = 20_000;
/// The most straight lines of a file, which can show a page many times.
const MAX_ALL_RULES: usize = 2_000_000;

type Matrix = [f64; 6];
const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// First `a`, then `b`.
fn times(a: Matrix, b: Matrix) -> Matrix {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn apply(m: Matrix, x: f64, y: f64) -> (f64, f64) {
    (x * m[0] + y * m[2] + m[4], x * m[1] + y * m[3] + m[5])
}

/// Text of one style and link.
#[derive(Debug, Clone)]
pub(crate) struct Run {
    pub(crate) text: String,
    pub(crate) style: Style,
    /// Index into [`Text::urls`].
    pub(crate) link: Option<usize>,
}

/// Glyphs on one baseline, shown one after the other. Coordinates are along
/// and across the writing direction, so that turned text reads as any other;
/// `y` grows upwards.
#[derive(Debug, Clone)]
pub(crate) struct Line {
    pub(crate) page: usize,
    direction: (f64, f64),
    pub(crate) x0: f64,
    pub(crate) x1: f64,
    pub(crate) y: f64,
    /// The size of its largest text.
    pub(crate) size: f64,
    pub(crate) runs: Vec<Run>,
    /// Where the first word ends and the second starts.
    pub(crate) first_word: (f64, Option<f64>),
    /// Split by a gap too wide for a space.
    pub(crate) columns: bool,
    /// Has a space.
    spaced: bool,
    /// Where it ends with the spaces after its last word.
    reach: f64,
    /// There is a gap before those spaces.
    jump: bool,
    /// The bytes of text in its runs.
    len: usize,
    /// The gaps wider than [`GUTTER`].
    pub(crate) gaps: Vec<Gap>,
    /// Index into [`Tags::cells`], for text that the file says is in one.
    pub(crate) cell: Option<usize>,
}

/// A gap in a line, with no space in it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Gap {
    /// Where the text after it starts in the line's.
    pub(crate) at: usize,
    pub(crate) x0: f64,
    pub(crate) x1: f64,
}

/// A straight line drawn along or across a page, in the page's coordinates.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rule {
    pub(crate) page: usize,
    pub(crate) ends: [(f64, f64); 2],
}

impl Line {
    pub(crate) fn text(&self) -> String {
        self.runs.iter().map(|run| run.text.as_str()).collect()
    }

    pub(crate) fn follows(&self, other: &Line) -> bool {
        self.page == other.page && self.direction == other.direction
    }

    /// Where a point of the page is in this line's coordinates.
    pub(crate) fn turn(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let (along, across) = self.direction;
        (x * along + y * across, y * along - x * across)
    }

    /// Where the text between the gaps is.
    pub(crate) fn chunks(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        let starts = std::iter::once(self.x0).chain(self.gaps.iter().map(|gap| gap.x1));
        let ends = self.gaps.iter().map(|gap| gap.x0).chain([self.x1]);
        starts.zip(ends)
    }

    /// The line in parts, cut at the gaps with these numbers.
    pub(crate) fn cut(mut self, numbers: &[usize]) -> Vec<Line> {
        let mut parts = Vec::with_capacity(numbers.len() + 1);
        for &gap in numbers.iter().rev() {
            let gaps = self.gaps.split_off(gap);
            let Gap { at, x0, x1 } = gaps[0];
            let mut runs = Vec::new();
            let mut start = self.len;
            while start > at {
                let Some(mut run) = self.runs.pop() else {
                    break;
                };
                start -= run.text.len();
                if start < at {
                    let text = run.text.split_off(at - start);
                    let (style, link) = (run.style, run.link);
                    self.runs
                        .push(std::mem::replace(&mut run, Run { text, style, link }));
                }
                runs.push(run);
            }
            runs.reverse();
            let rest = gaps[1..].iter().map(|gap| Gap {
                at: gap.at - at,
                ..*gap
            });
            let mut part = Line {
                x0: x1,
                runs,
                len: self.len - at,
                gaps: rest.collect(),
                ..self.clone_empty()
            };
            // Where its first word ends: glyphs are not kept one by one.
            let text = part.text();
            let word = text.split_whitespace().next().map_or(0, str::len);
            let share = word as f64 / text.trim_end().len().max(1) as f64;
            part.first_word.0 = x1 + (part.x1 - x1) * share;
            parts.push(part);
            (self.x1, self.reach, self.len) = (x0, x0, at);
        }
        parts.push(self);
        parts.reverse();
        for part in &mut parts {
            part.columns = part
                .gaps
                .iter()
                .any(|gap| gap.x1 - gap.x0 > COLUMN * part.size);
        }
        parts
    }

    fn clone_empty(&self) -> Line {
        Line {
            runs: Vec::new(),
            gaps: Vec::new(),
            first_word: (self.x0, None),
            ..*self
        }
    }
}

/// The text of a document's pages.
#[derive(Default)]
pub(crate) struct Text {
    pub(crate) lines: Vec<Line>,
    pub(crate) urls: Vec<String>,
    pub(crate) rules: Vec<Rule>,
    pub(crate) tags: Tags,
    /// The spaces that the file has, and the gaps that can only be spaces.
    spaces: usize,
    blanks: usize,
}

impl Text {
    /// The file leaves gaps for the spaces between words, as LaTeX does.
    pub(crate) fn has_gaps_for_spaces(&self) -> bool {
        self.blanks > self.spaces
    }
}

/// The straight lines of a path until it is painted, each with the number of its shape.
#[derive(Default)]
struct Path {
    lines: Vec<(usize, [(f64, f64); 2])>,
    shape: usize,
    start: (f64, f64),
    at: (f64, f64),
}

impl Path {
    fn start(&mut self, at: (f64, f64)) {
        self.shape += 1;
        (self.start, self.at) = (at, at);
    }

    fn line(&mut self, to: (f64, f64)) {
        if self.lines.len() < MAX_RULES {
            self.lines.push((self.shape, [self.at, to]));
        }
        self.at = to;
    }

    /// The lines along or across the page that painting it shows: those that are drawn,
    /// and the filled shapes as thin as a line.
    fn rules(&self, stroke: bool) -> Vec<[(f64, f64); 2]> {
        if stroke {
            let lines = self.lines.iter().map(|(_, line)| *line);
            return lines
                .filter(|[a, b]| (a.0 - b.0).abs() < 0.5 || (a.1 - b.1).abs() < 0.5)
                .collect();
        }
        let shapes = self.lines.chunk_by(|a, b| a.0 == b.0);
        let thin = shapes.filter_map(|shape| {
            let points = || shape.iter().flat_map(|(_, line)| line);
            let least = |axis: fn(&(f64, f64)) -> f64| points().map(axis).fold(f64::MAX, f64::min);
            let most = |axis: fn(&(f64, f64)) -> f64| points().map(axis).fold(f64::MIN, f64::max);
            let (x0, x1) = (least(|p| p.0), most(|p| p.0));
            let (y0, y1) = (least(|p| p.1), most(|p| p.1));
            let (x, y) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            match (x1 - x0, y1 - y0) {
                (width, height) if height <= THIN && width > height => Some([(x0, y), (x1, y)]),
                (width, height) if width <= THIN && height > width => Some([(x, y0), (x, y1)]),
                _ => None,
            }
        });
        thin.collect()
    }
}

#[derive(Clone)]
struct State {
    ctm: Matrix,
    font: Option<Rc<Font>>,
    size: f64,
    char_space: f64,
    word_space: f64,
    stretch: f64,
    leading: f64,
    rise: f64,
}

impl State {
    fn new(ctm: Matrix) -> Self {
        State {
            ctm,
            font: None,
            size: 0.0,
            char_space: 0.0,
            word_space: 0.0,
            stretch: 1.0,
            leading: 0.0,
            rise: 0.0,
        }
    }
}

/// A marked content sequence.
#[derive(Default)]
struct Mark {
    /// Page numbers, running heads, borders: not the document's content.
    artifact: bool,
    /// `ActualText` replaces what the sequence shows; `Some("")` once written.
    actual: Option<String>,
    /// The table cell it is in.
    cell: Option<usize>,
}

pub(crate) struct Reader<'f, 'i> {
    file: &'f File<'i>,
    limits: Limits,
    fonts: HashMap<*const Obj, Rc<Font>>,
    marks: Vec<Mark>,
    pub(crate) text: Text,
    page: usize,
    /// The page's dictionary, which the tags know it by.
    page_dict: *const Dict,
    /// Straight lines on the page so far.
    rules: usize,
    /// The page's links: rectangle and index into `urls`.
    links: Vec<([f64; 4], usize)>,
    /// The links at the height of the glyph before, and that height.
    near: (f64, Vec<([f64; 4], usize)>),
    glyphs: u64,
    unknown: u64,
    tested: u64,
}

fn numbers<const N: usize>(file: &File, list: &[Obj]) -> Option<[f64; N]> {
    let mut out = [0.0; N];
    for (i, out) in out.iter_mut().enumerate() {
        *out = file.resolve(list.get(i)?).num()?;
    }
    Some(out)
}

impl<'f, 'i> Reader<'f, 'i> {
    pub(crate) fn new(file: &'f File<'i>, limits: &Limits) -> Self {
        Reader {
            file,
            limits: *limits,
            fonts: HashMap::new(),
            marks: Vec::new(),
            text: Text {
                tags: Tags::read(file),
                ..Text::default()
            },
            page: 0,
            page_dict: std::ptr::null(),
            rules: 0,
            links: Vec::new(),
            near: (f64::NAN, Vec::new()),
            glyphs: 0,
            unknown: 0,
            tested: 0,
        }
    }

    /// `UnsupportedFeature` when more than a tenth of the glyphs shown have no
    /// known character: the text would be useless.
    pub(crate) fn finish(self) -> Result<Text> {
        if self.unknown * 10 > self.glyphs {
            return Err(Error::UnsupportedFeature("pdf: font without a Unicode map"));
        }
        Ok(self.text)
    }

    pub(crate) fn page(&mut self, page: &Dict, resources: &Dict) -> Result<()> {
        let file = self.file;
        self.page += 1;
        self.page_dict = std::ptr::from_ref(page);
        self.rules = 0;
        self.links.clear();
        self.near.0 = f64::NAN;
        let annotations = file.get(page, "Annots").array().iter();
        let annotations: Vec<&Dict> = annotations
            .filter_map(|annotation| file.resolve(annotation).dict())
            .collect();
        for annotation in &annotations {
            let action = file.get(annotation, "A").dict();
            let url = action.map_or(&Obj::Null, |action| file.get(action, "URI"));
            let rect = numbers(file, file.get(annotation, "Rect").array());
            if let (Obj::Str(url), Some([a, b, c, d])) = (url, rect) {
                let url = String::from_utf8_lossy(url).into_owned();
                if self.text.urls.last() != Some(&url) {
                    self.text.urls.push(url);
                }
                let rect = [a.min(c), b.min(d), a.max(c), b.max(d)];
                self.links.push((rect, self.text.urls.len() - 1));
            }
        }

        // The streams of `Contents` are one: a break between them can be anywhere
        // between two words.
        let mut content = Vec::new();
        let parts = match file.get(page, "Contents") {
            Obj::Array(parts) => parts.iter().collect(),
            Obj::Null if page.contains_key(&b"Contents"[..]) => {
                return Err(Error::Corrupt("pdf: missing page content"));
            }
            Obj::Null => Vec::new(),
            one => vec![one],
        };
        for part in parts {
            let Obj::Stream(dict, data) = file.resolve(part) else {
                return Err(Error::Corrupt("pdf: missing page content"));
            };
            content.extend(file.data(dict, data.clone())?);
            content.push(b'\n');
        }
        self.run(&content, resources, IDENTITY, 0)?;
        self.marks.clear();

        for annotation in annotations {
            self.annotation(annotation)?;
        }
        Ok(())
    }

    /// Shows an annotation's appearance: a form field's value is only there.
    fn annotation(&mut self, annotation: &Dict) -> Result<()> {
        const HIDDEN: u32 = 2 | 32;
        let file = self.file;
        let flags = file.get(annotation, "F").num().unwrap_or(0.0) as u32;
        let kind = file.get(annotation, "Subtype").name();
        if flags & HIDDEN != 0 || matches!(kind, Some(b"Link" | b"Popup")) {
            return Ok(());
        }
        let Some(looks) = file.get(annotation, "AP").dict() else {
            return Ok(());
        };
        let look = match (file.get(looks, "N"), file.get(annotation, "AS").name()) {
            (Obj::Dict(states), Some(state)) => {
                file.resolve(states.get(state).unwrap_or(&Obj::Null))
            }
            (look, _) => look,
        };
        let (Obj::Stream(form, _), Some([left, bottom, ..])) = (
            look,
            numbers::<4>(file, file.get(annotation, "Rect").array()),
        ) else {
            return Ok(());
        };
        let bbox = numbers::<4>(file, file.get(form, "BBox").array()).unwrap_or_default();
        // shortcut: placed by its lower left corner, unscaled: the text and its order
        // are right, and its size when the box fits the rectangle, as it nearly always does.
        let place = [1.0, 0.0, 0.0, 1.0, left - bbox[0], bottom - bbox[1]];
        self.form(look, &Dict::new(), place, 0)
    }

    fn form(&mut self, form: &Obj, resources: &Dict, ctm: Matrix, depth: u32) -> Result<()> {
        let Obj::Stream(dict, data) = form else {
            return Ok(());
        };
        if depth == MAX_FORMS {
            return Err(Error::LimitExceeded("pdf: nested forms"));
        }
        let matrix = numbers(self.file, self.file.get(dict, "Matrix").array()).unwrap_or(IDENTITY);
        let resources = self.file.get(dict, "Resources").dict().unwrap_or(resources);
        let content = self.file.data(dict, data.clone())?;
        self.run(&content, resources, times(matrix, ctm), depth + 1)
    }

    fn run(&mut self, content: &[u8], resources: &Dict, ctm: Matrix, depth: u32) -> Result<()> {
        const TOO_DEEP: Error = Error::LimitExceeded("pdf: graphics nesting");
        let file = self.file;
        let resource = |kind, name: &[u8]| {
            let kind = file.get(resources, kind).dict()?;
            Some(file.resolve(kind.get(name)?))
        };
        let max = self.limits.max_data_nodes;
        let mut lexer = Lexer::new(content, 0, false, max);
        let mut operands: Vec<Obj> = Vec::new();
        let mut state = State::new(ctm);
        let mut saved: Vec<State> = Vec::new();
        let (mut matrix, mut line) = (IDENTITY, IDENTITY);
        let marks = self.marks.len();
        let mut path = Path::default();
        while let Some(token) = lexer.next_token()? {
            let word = match token {
                Token::Obj(obj) => {
                    operands.push(obj);
                    continue;
                }
                Token::Op(word) => word,
            };
            let num = |i: usize| operands.get(i).and_then(Obj::num).unwrap_or(0.0);
            let next_line = |line: Matrix, x, y| times([1.0, 0.0, 0.0, 1.0, x, y], line);
            match word {
                b"q" => {
                    if saved.len() == MAX_NESTING {
                        return Err(TOO_DEEP);
                    }
                    saved.push(state.clone());
                }
                b"Q" => state = saved.pop().unwrap_or(state),
                b"cm" => {
                    state.ctm = times([num(0), num(1), num(2), num(3), num(4), num(5)], state.ctm);
                }
                b"BT" => (matrix, line) = (IDENTITY, IDENTITY),
                b"Tc" => state.char_space = num(0),
                b"Tw" => state.word_space = num(0),
                b"Tz" => state.stretch = num(0) / 100.0,
                b"TL" => state.leading = num(0),
                b"Ts" => state.rise = num(0),
                b"Tf" => {
                    state.size = num(1);
                    let font = operands.first().and_then(Obj::name);
                    state.font = match font.and_then(|name| resource("Font", name)) {
                        Some(font) => Some(self.font(font)?),
                        None => None,
                    };
                }
                b"Td" | b"TD" => {
                    if word == b"TD" {
                        state.leading = -num(1);
                    }
                    line = next_line(line, num(0), num(1));
                    matrix = line;
                }
                b"Tm" => {
                    line = [num(0), num(1), num(2), num(3), num(4), num(5)];
                    matrix = line;
                }
                b"T*" => {
                    line = next_line(line, 0.0, -state.leading);
                    matrix = line;
                }
                b"Tj" | b"TJ" | b"'" | b"\"" => {
                    if word == b"\"" {
                        state.word_space = num(0);
                        state.char_space = num(1);
                    }
                    if matches!(word, b"'" | b"\"") {
                        line = next_line(line, 0.0, -state.leading);
                        matrix = line;
                    }
                    match operands.last() {
                        Some(Obj::Array(items)) => {
                            for item in items {
                                self.show(item, &state, &mut matrix)?;
                            }
                        }
                        Some(item) => self.show(item, &state, &mut matrix)?,
                        None => {}
                    }
                }
                b"Do" => {
                    let object = operands.first().and_then(Obj::name);
                    if let Some(object) = object.and_then(|name| resource("XObject", name)) {
                        let kind = object.dict().map(|dict| file.get(dict, "Subtype"));
                        if kind.and_then(Obj::name) == Some(b"Form") {
                            self.form(object, resources, state.ctm, depth)?;
                        }
                    }
                }
                b"m" => path.start(apply(state.ctm, num(0), num(1))),
                b"l" => path.line(apply(state.ctm, num(0), num(1))),
                b"h" => path.line(path.start),
                b"c" => path.at = apply(state.ctm, num(4), num(5)),
                b"v" | b"y" => path.at = apply(state.ctm, num(2), num(3)),
                b"re" => {
                    let (x, y, width, height) = (num(0), num(1), num(2), num(3));
                    path.start(apply(state.ctm, x, y));
                    path.line(apply(state.ctm, x + width, y));
                    path.line(apply(state.ctm, x + width, y + height));
                    path.line(apply(state.ctm, x, y + height));
                    path.line(path.start);
                }
                b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*" | b"f" | b"F" | b"f*" | b"n" => {
                    if matches!(word, b"s" | b"b" | b"b*") {
                        path.line(path.start);
                    }
                    let rules = match word {
                        b"n" => Vec::new(),
                        _ => path.rules(!matches!(word, b"f" | b"F" | b"f*")),
                    };
                    self.rules += rules.len();
                    let all = self.text.rules.len() + rules.len();
                    if self.rules <= MAX_RULES && all <= MAX_ALL_RULES {
                        let page = self.page;
                        let rules = rules.into_iter().map(|ends| Rule { page, ends });
                        self.text.rules.extend(rules);
                    }
                    path = Path::default();
                }
                b"BMC" | b"BDC" => {
                    if self.marks.len() == MAX_NESTING {
                        return Err(TOO_DEEP);
                    }
                    let properties = match operands.get(1) {
                        Some(Obj::Name(name)) => resource("Properties", name),
                        inline => inline,
                    };
                    let actual = properties
                        .and_then(Obj::dict)
                        .map(|p| file.get(p, "ActualText"));
                    let id = properties.and_then(Obj::dict).map(|p| file.get(p, "MCID"));
                    let id = id.and_then(Obj::num).filter(|_| depth == 0);
                    let cell = id.and_then(|id| self.text.tags.cell(self.page_dict, id));
                    let cell = cell.or(self.marks.last().and_then(|mark| mark.cell));
                    self.marks.push(Mark {
                        cell,
                        artifact: operands.first().and_then(Obj::name) == Some(b"Artifact"),
                        actual: match actual {
                            Some(Obj::Str(text)) => Some(text_string(text)),
                            _ => None,
                        },
                    });
                }
                b"EMC" => {
                    if self.marks.len() > marks {
                        self.marks.pop();
                    }
                }
                // An inline image: `BI`, its keys, `ID`, a space, its data, `EI`.
                b"ID" => {
                    let data = content.get(lexer.pos + 1..).unwrap_or_default();
                    let end = data
                        .windows(4)
                        .position(|w| is_space(w[0]) && &w[1..3] == b"EI" && is_space(w[3]));
                    lexer.pos = end.map_or(content.len(), |end| lexer.pos + 1 + end + 3);
                }
                _ => {}
            }
            operands.clear();
            lexer.left = max;
        }
        self.marks.truncate(marks);
        Ok(())
    }

    fn font(&mut self, font: &Obj) -> Result<Rc<Font>> {
        // The objects of `file` do not move, so an address stands for a font.
        let key = std::ptr::from_ref(font);
        if let Some(font) = self.fonts.get(&key) {
            return Ok(Rc::clone(font));
        }
        let dict = font
            .dict()
            .ok_or(Error::Corrupt("pdf: font is not a dictionary"))?;
        let loaded = Font::load(self.file, dict, self.limits.max_data_nodes)?;
        let loaded = Rc::new(loaded);
        self.fonts.insert(key, Rc::clone(&loaded));
        Ok(loaded)
    }

    /// Shows a string, or moves by a number, both as `TJ` takes them.
    fn show(&mut self, item: &Obj, state: &State, matrix: &mut Matrix) -> Result<()> {
        let mut bytes = match item {
            Obj::Str(bytes) => &bytes[..],
            Obj::Num(n) => {
                let x = -n / 1000.0 * state.size * state.stretch;
                *matrix = times([1.0, 0.0, 0.0, 1.0, x, 0.0], *matrix);
                return Ok(());
            }
            _ => return Ok(()),
        };
        if bytes.is_empty() {
            return Ok(());
        }
        let font = state
            .font
            .as_ref()
            .ok_or(Error::Corrupt("pdf: text without a font"))?;
        while !bytes.is_empty() {
            let (glyph, rest) = font.glyph(bytes);
            bytes = rest;
            let place = [
                state.size * state.stretch,
                0.0,
                0.0,
                state.size,
                0.0,
                state.rise,
            ];
            let place = times(times(place, *matrix), state.ctm);
            let word = if glyph.is_space {
                state.word_space
            } else {
                0.0
            };
            let advance = glyph.width * state.size + state.char_space + word;
            *matrix = times([1.0, 0.0, 0.0, 1.0, advance * state.stretch, 0.0], *matrix);
            let spacing = if state.size == 0.0 {
                0.0
            } else {
                state.char_space / state.size
            };
            let width = glyph.width + spacing.max(0.0);
            self.place(glyph.text, width, place, font)?;
        }
        Ok(())
    }

    /// Adds a glyph `width` wide in the space `place` maps to the page.
    fn place(
        &mut self,
        text: Option<String>,
        width: f64,
        place: Matrix,
        font: &Font,
    ) -> Result<()> {
        self.glyphs += 1;
        self.limits.check_data_nodes(self.glyphs)?;
        if self.marks.iter().any(|mark| mark.artifact) {
            return Ok(());
        }
        let actual = self.marks.iter_mut().find_map(|mark| mark.actual.as_mut());
        let text = match (actual, text) {
            (Some(actual), _) => std::mem::take(actual),
            (None, Some(text)) => text,
            (None, None) => {
                self.unknown += 1;
                char::REPLACEMENT_CHARACTER.into()
            }
        };
        self.file.spend(text.len())?;

        let length = place[0].hypot(place[1]);
        let size = place[2].hypot(place[3]) * font.height;
        if !(length > 0.0 && size > 0.0 && size.is_finite()) {
            return Ok(());
        }
        let round = |n: f64| (n * 100.0).round() / 100.0;
        let direction = (round(place[0] / length), round(place[1] / length));
        let along = |(x, y): (f64, f64)| x * direction.0 + y * direction.1;
        let (start, end) = (apply(place, 0.0, 0.0), apply(place, width, 0.0));
        let (x0, x1) = (along(start), along(end).max(along(start)));
        let y = start.1 * direction.0 - start.0 * direction.1;

        let middle = apply(place, width / 2.0, 0.2);
        if self.near.0 != middle.1 {
            let at_height =
                |([_, bottom, _, top], _): &&([f64; 4], usize)| (bottom..=top).contains(&&middle.1);
            self.tested += self.links.len() as u64;
            self.near.1.clear();
            self.near.1.extend(self.links.iter().filter(at_height));
            self.near.0 = middle.1;
        }
        self.tested += self.near.1.len() as u64;
        if self.tested > 1 << 32 {
            return Err(Error::LimitExceeded("pdf: links"));
        }
        let mut near = self.near.1.iter();
        let link = near.find(|([left, _, right, _], _)| (left..=right).contains(&&middle.0));
        let link = link.map(|&(_, url)| url);

        let style = font.style;
        let cell = self.marks.last().and_then(|mark| mark.cell);
        let same = self.text.lines.last().filter(|line| {
            let taller = line.size.max(size);
            line.page == self.page
                && line.direction == direction
                && line.cell == cell
                && (line.y - y).abs() < 0.5 * taller
                && x0 - line.x1 > -0.5 * taller
        });
        if same.is_none() {
            if text.trim().is_empty() {
                return Ok(());
            }
            // A line takes the memory of many glyphs.
            self.glyphs += 12;
            self.text.lines.push(Line {
                page: self.page,
                direction,
                x0,
                x1: x0,
                y,
                size,
                runs: Vec::new(),
                first_word: (x0, None),
                columns: false,
                spaced: false,
                reach: x0,
                jump: false,
                len: 0,
                gaps: Vec::new(),
                cell,
            });
        }
        let Some(line) = self.text.lines.last_mut() else {
            return Ok(());
        };
        let gap = (x0 - line.x1) / size;
        let ends_in_space = |line: &Line| {
            line.runs
                .last()
                .is_none_or(|run| run.text.ends_with(char::is_whitespace))
        };
        let blank = !text.is_empty() && text.chars().all(char::is_whitespace);
        self.text.spaces += usize::from(blank);
        line.jump |= x0 - line.reach > GUTTER * size;
        if gap > SPACE && !blank && !text.is_empty() {
            self.text.blanks += usize::from(gap < GUTTER);
            // Code keeps its columns: as many spaces as fit the gap.
            let code = style.mono && line.runs.last().is_some_and(|run| run.style.mono);
            let count = if code && width > 0.0 {
                (gap / width).round().clamp(1.0, 200.0) as usize
            } else {
                usize::from(!ends_in_space(line))
            };
            line.push(&" ".repeat(count), style, link);
            if std::mem::take(&mut line.jump) {
                self.glyphs += 1;
                line.gaps.push(Gap {
                    at: line.len,
                    x0: line.x1,
                    x1: x0,
                });
            }
        }
        line.columns |= gap > COLUMN && !blank;
        if !(blank && ends_in_space(line) && !style.mono) {
            if !blank && line.first_word.1.is_none() {
                if line.spaced {
                    line.first_word.1 = Some(x0);
                } else {
                    line.first_word.0 = x1;
                }
            }
            line.push(&text, style, link);
        }
        line.reach = line.reach.max(x1);
        // Trailing spaces do not make a line longer.
        if !blank {
            line.x1 = line.x1.max(x1);
            line.size = line.size.max(size);
            if size >= line.size {
                line.y = y;
            }
        } else if style.mono {
            line.x1 = line.x1.max(x1);
        }
        Ok(())
    }
}

impl Line {
    fn push(&mut self, text: &str, style: Style, link: Option<usize>) {
        self.spaced |= text.contains(char::is_whitespace);
        self.len += text.len();
        match self.runs.last_mut() {
            Some(run) if run.style == style && run.link == link => run.text.push_str(text),
            _ if text.is_empty() => {}
            _ => self.runs.push(Run {
                text: text.to_owned(),
                style,
                link,
            }),
        }
    }
}

/// A text string of the file's dictionaries: UTF-16 or UTF-8 with a byte order
/// mark, else one byte per character.
fn text_string(bytes: &[u8]) -> String {
    match bytes {
        [0xFE, 0xFF, ..] | [0xEF, 0xBB, 0xBF, ..] => primateria_core::text::decode_text(bytes)
            .map_or_else(|_| String::new(), |t| t.into_owned()),
        _ => primateria_core::text::decode_windows_1252(bytes),
    }
}
