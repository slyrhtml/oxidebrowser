//! Turns an `<svg>` element into a list of shapes to paint.

use std::{collections::HashMap, sync::Arc};

use oxide_dom::{Document, Element, NodeId};
use oxide_style::{Color, Length, LineCap, LineJoin, Paint, StyleTree, SvgStyle};

use crate::{
    geometry::{Matrix, Point, point, transform},
    path::{self, Segment},
};

const MAX_SHAPES: usize = 20_000;
/// Elements visited, counting each time a `<use>` repeats them.
const MAX_VISITS: usize = 100_000;
const MAX_SEGMENTS: usize = 500_000;
const MAX_DEPTH: usize = 32;
const MAX_STOPS: usize = 64;

/// The elements of a document by id.
pub type Ids<'a> = HashMap<&'a str, NodeId>;

/// Gathers the ids once, for every picture in the document.
pub fn ids(doc: &Document) -> Ids<'_> {
    let mut ids = Ids::new();
    for node in doc.descendants(doc.root()) {
        if let Some(id) = doc.element(node).and_then(Element::id) {
            ids.entry(id).or_insert(node);
        }
    }
    ids
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Fit {
    Stretch,
    /// All of the view box shows.
    Meet,
    /// The view box covers everything.
    Slice,
}

/// How a view box sits in the space given to it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Aspect {
    pub fit: Fit,
    /// Where leftover room goes, from 0 to 1 along each axis.
    pub align: (f32, f32),
}

impl Aspect {
    fn parse(text: Option<&str>) -> Self {
        let mut aspect = Self {
            fit: Fit::Meet,
            align: (0.5, 0.5),
        };
        let mut words = text.unwrap_or("").split_ascii_whitespace();
        let mut first = words.next();
        if first == Some("defer") {
            first = words.next();
        }
        if let Some(word) = first {
            if word == "none" {
                aspect.fit = Fit::Stretch;
            } else if let (Some(x), Some(y)) = (word.get(1..4), word.get(5..8)) {
                let place = |s: &str| match s {
                    "Min" => 0.0,
                    "Max" => 1.0,
                    _ => 0.5,
                };
                aspect.align = (place(x), place(y));
            }
        }
        if words.next() == Some("slice") && aspect.fit == Fit::Meet {
            aspect.fit = Fit::Slice;
        }
        aspect
    }

    /// Maps `view` (x, y, width, height) onto a space of the given size.
    pub(crate) fn place(self, view: [f32; 4], width: f32, height: f32) -> Matrix {
        let [x, y, w, h] = view;
        let (mut sx, mut sy) = (width / w, height / h);
        match self.fit {
            Fit::Stretch => {}
            Fit::Meet => sx = sx.min(sy),
            Fit::Slice => sx = sx.max(sy),
        }
        if self.fit != Fit::Stretch {
            sy = sx;
        }
        let dx = (width - w * sx) * self.align.0;
        let dy = (height - h * sy) * self.align.1;
        Matrix::translate(dx - x * sx, dy - y * sy).then_within(Matrix::scale(sx, sy))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Spread {
    Pad,
    Reflect,
    Repeat,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Line {
    /// From one point to another.
    Linear(Point, Point),
    /// Out from a center to a radius.
    Radial(Point, f32),
}

#[derive(Debug)]
pub(crate) struct Gradient {
    pub line: Line,
    pub stops: Vec<(f32, Color)>,
    pub spread: Spread,
    /// From the space the gradient is written in to the shape's.
    pub to_shape: Matrix,
}

#[derive(Debug, Clone)]
pub(crate) enum Brush {
    Color(Color),
    /// With how opaque to draw it.
    Gradient(Arc<Gradient>, f32),
}

#[derive(Debug, Clone)]
pub(crate) struct Stroke {
    pub brush: Brush,
    pub width: f32,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f32,
    pub dashes: Arc<[f32]>,
    pub dash_offset: f32,
}

#[derive(Debug)]
pub(crate) struct Shape {
    pub path: Vec<Segment>,
    /// From the shape's space to the picture's view box.
    pub to_view: Matrix,
    /// The brush, and whether the even-odd rule fills it.
    pub fill: Option<(Brush, bool)>,
    pub stroke: Option<Stroke>,
}

/// A picture, ready to be drawn at any size.
#[derive(Debug)]
pub struct Scene {
    pub(crate) natural: (f32, f32),
    pub(crate) view: [f32; 4],
    pub(crate) aspect: Aspect,
    pub(crate) shapes: Vec<Shape>,
}

impl Scene {
    /// The size the picture asks to be shown at.
    pub fn natural(&self) -> (f32, f32) {
        self.natural
    }

    /// About how much memory the picture takes.
    pub fn bytes(&self) -> usize {
        self.shapes
            .iter()
            .map(|s| size_of::<Shape>() + s.path.len() * size_of::<Segment>())
            .sum()
    }
}

/// What a shape inherits.
#[derive(Debug, Clone)]
struct State {
    fill: Paint,
    stroke: Paint,
    width: f32,
    even_odd: bool,
    cap: LineCap,
    join: LineJoin,
    miter_limit: f32,
    dashes: Arc<[f32]>,
    dash_offset: f32,
    fill_opacity: f32,
    stroke_opacity: f32,
    /// The product of every `opacity` down to here.
    opacity: f32,
    color: Color,
    visible: bool,
}

impl State {
    fn initial(color: Color) -> Self {
        Self {
            fill: Paint::Color(Color::BLACK),
            stroke: Paint::None,
            width: 1.0,
            even_odd: false,
            cap: LineCap::default(),
            join: LineJoin::default(),
            miter_limit: 4.0,
            dashes: Arc::default(),
            dash_offset: 0.0,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            opacity: 1.0,
            color,
            visible: true,
        }
    }

    fn take(&mut self, own: &SvgStyle) {
        macro_rules! copy {
            ($from:ident, $to:ident) => {
                if let Some(value) = &own.$from {
                    self.$to = value.clone();
                }
            };
        }
        copy!(fill, fill);
        copy!(stroke, stroke);
        copy!(stroke_width, width);
        copy!(even_odd, even_odd);
        copy!(line_cap, cap);
        copy!(line_join, join);
        copy!(miter_limit, miter_limit);
        copy!(dashes, dashes);
        copy!(dash_offset, dash_offset);
        copy!(fill_opacity, fill_opacity);
        copy!(stroke_opacity, stroke_opacity);
        if let Some(opacity) = own.opacity {
            self.opacity *= opacity;
        }
    }
}

/// A length attribute, with percentages of `of`. Other units are taken at the
/// usual screen sizes, and `em` as 16 pixels.
fn measure(text: &str, of: f32) -> Option<f32> {
    let text = text.trim();
    let end = text
        .find(|c: char| c.is_ascii_alphabetic() && !matches!(c, 'e' | 'E') || c == '%')
        .unwrap_or(text.len());
    let number: f32 = text[..end]
        .trim()
        .parse()
        .ok()
        .filter(|n: &f32| n.is_finite())?;
    let unit = match &text[end..] {
        "" | "px" => 1.0,
        "%" => of / 100.0,
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        "mm" => 96.0 / 25.4,
        "cm" => 96.0 / 2.54,
        "in" => 96.0,
        "em" | "rem" => 16.0,
        _ => return None,
    };
    Some(number * unit)
}

fn view_box(element: &Element) -> Option<[f32; 4]> {
    let numbers = path::numbers(element.attr("viewbox")?);
    match numbers[..] {
        [x, y, w, h] if w > 0.0 && h > 0.0 => Some([x, y, w, h]),
        _ => None,
    }
}

struct Builder<'a> {
    doc: &'a Document,
    styles: &'a StyleTree,
    ids: &'a Ids<'a>,
    shapes: Vec<Shape>,
    visits: usize,
    segments: usize,
    /// The size percentages are of.
    viewport: (f32, f32),
}

/// Reads the picture that the `<svg>` element `svg` describes.
pub fn from_element(doc: &Document, styles: &StyleTree, svg: NodeId, ids: &Ids<'_>) -> Scene {
    let element = doc.element(svg);
    let attr = |name: &str| element.and_then(|e| e.attr(name));
    let view = element.and_then(view_box);
    // A percentage says nothing about the picture's own size.
    let size = |name: &str| {
        attr(name)
            .filter(|v| !v.trim().ends_with('%'))
            .and_then(|v| measure(v, 0.0))
            .map(|v| v.max(0.0))
    };
    let (mut width, mut height) = (size("width"), size("height"));
    // Without a view box, the content is drawn in CSS pixels, so a size the
    // stylesheet gives is the space it has.
    if view.is_none()
        && let Some(style) = styles.get(svg)
    {
        let fixed = |length| match length {
            Some(Length::Px(px)) => Some(f32::max(px, 0.0)),
            _ => None,
        };
        width = fixed(style.width).or(width);
        height = fixed(style.height).or(height);
    }
    let natural = match (width, height, view) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some([_, _, vw, vh])) => (w, w * vh / vw),
        (None, Some(h), Some([_, _, vw, vh])) => (h * vw / vh, h),
        (None, None, Some([_, _, vw, vh])) => (vw, vh),
        (w, h, None) => (w.unwrap_or(300.0), h.unwrap_or(150.0)),
    };
    let view = view.unwrap_or([0.0, 0.0, natural.0.max(1.0), natural.1.max(1.0)]);

    let mut builder = Builder {
        doc,
        styles,
        ids,
        shapes: Vec::new(),
        visits: 0,
        segments: 0,
        viewport: (view[2], view[3]),
    };
    let color = styles.get(svg).map_or(Color::BLACK, |s| s.color);
    let mut state = State::initial(color);
    if let Some(style) = styles.get(svg) {
        if let Some(own) = &style.svg {
            state.take(own);
        }
        state.visible = style.visible;
    }
    for &child in doc.children(svg) {
        builder.walk(child, &state, Matrix::IDENTITY, 0, false);
    }
    Scene {
        natural,
        view,
        aspect: Aspect::parse(attr("preserveaspectratio")),
        shapes: builder.shapes,
    }
}

impl<'a> Builder<'a> {
    fn element(&self, node: NodeId) -> Option<&'a Element> {
        self.doc.element(node)
    }

    /// The element an `href="#id"` names.
    fn referred(&self, element: &Element) -> Option<NodeId> {
        let href = element
            .attr("href")
            .or_else(|| element.attr("xlink:href"))?;
        self.ids.get(href.trim().strip_prefix('#')?).copied()
    }

    /// The state inside `node`, or `None` if nothing there is drawn.
    /// `referred` is for content brought in by `<use>`, which may be written
    /// somewhere that is itself not shown, and so has no computed style.
    fn enter(&self, node: NodeId, parent: &State, referred: bool) -> Option<State> {
        let element = self.element(node)?;
        let mut state = parent.clone();
        match self.styles.get(node) {
            Some(style) => {
                if style.transparent {
                    return None;
                }
                if let Some(own) = &style.svg {
                    state.take(own);
                }
                state.visible = style.visible;
                // A color the element sets for itself, not one it inherits.
                let above = self.doc.parent(node).and_then(|p| self.styles.get(p));
                if above.is_none_or(|above| above.color != style.color) {
                    state.color = style.color;
                }
            }
            None if referred && element.attr("display") != Some("none") => {
                state.take(&SvgStyle::from_attributes(element));
            }
            None => return None,
        }
        Some(state)
    }

    fn walk(&mut self, node: NodeId, parent: &State, matrix: Matrix, depth: usize, referred: bool) {
        self.visits += 1;
        if depth > MAX_DEPTH
            || self.visits > MAX_VISITS
            || self.shapes.len() >= MAX_SHAPES
            || self.segments >= MAX_SEGMENTS
        {
            return;
        }
        let Some(element) = self.element(node) else {
            return;
        };
        let name = element.name.as_str();
        // These only hold what others refer to, or words about the picture.
        if !matches!(
            name,
            "svg"
                | "g"
                | "a"
                | "switch"
                | "use"
                | "path"
                | "rect"
                | "circle"
                | "ellipse"
                | "line"
                | "polyline"
                | "polygon"
        ) {
            return;
        }
        let Some(state) = self.enter(node, parent, referred) else {
            return;
        };
        let matrix = match element.attr("transform") {
            Some(text) => matrix.then_within(transform(text)),
            None => matrix,
        };
        let (width, height) = self.viewport;
        let across = |name: &str| element.attr(name).and_then(|v| measure(v, width));
        let down = |name: &str| element.attr(name).and_then(|v| measure(v, height));
        let around = |name: &str| {
            let diagonal = (width.hypot(height)) / std::f32::consts::SQRT_2;
            element.attr(name).and_then(|v| measure(v, diagonal))
        };
        match name {
            "g" | "a" => self.children(node, &state, matrix, depth, referred),
            "switch" => {
                let first = self
                    .doc
                    .children(node)
                    .iter()
                    .find(|&&c| self.element(c).is_some());
                if let Some(&first) = first {
                    self.walk(first, &state, matrix, depth + 1, referred);
                }
            }
            "svg" => {
                let size = (across("width"), down("height"));
                let at = (across("x").unwrap_or(0.0), down("y").unwrap_or(0.0));
                self.viewbox(node, &state, matrix, at, size, depth, referred);
            }
            "use" => {
                let Some(target) = self.referred(element) else {
                    return;
                };
                let matrix = matrix.then_within(Matrix::translate(
                    across("x").unwrap_or(0.0),
                    down("y").unwrap_or(0.0),
                ));
                match self.doc.tag(target) {
                    Some("symbol" | "svg") => {
                        let Some(inner) = self.enter(target, &state, true) else {
                            return;
                        };
                        let size = (across("width"), down("height"));
                        self.viewbox(target, &inner, matrix, (0.0, 0.0), size, depth, true);
                    }
                    _ => self.walk(target, &state, matrix, depth + 1, true),
                }
            }
            _ => {
                let most = MAX_SEGMENTS - self.segments;
                let path = match name {
                    "path" => path::parse(element.attr("d").unwrap_or(""), most),
                    "rect" => {
                        let (rx, ry) = (across("rx"), down("ry"));
                        path::rect(
                            across("x").unwrap_or(0.0),
                            down("y").unwrap_or(0.0),
                            across("width").unwrap_or(0.0),
                            down("height").unwrap_or(0.0),
                            // One radius alone is used both ways.
                            rx.or(ry).unwrap_or(0.0),
                            ry.or(rx).unwrap_or(0.0),
                        )
                    }
                    "circle" => {
                        let r = around("r").unwrap_or(0.0);
                        path::ellipse(across("cx").unwrap_or(0.0), down("cy").unwrap_or(0.0), r, r)
                    }
                    "ellipse" => path::ellipse(
                        across("cx").unwrap_or(0.0),
                        down("cy").unwrap_or(0.0),
                        across("rx").unwrap_or(0.0),
                        down("ry").unwrap_or(0.0),
                    ),
                    "line" => vec![
                        Segment::Move(point(
                            across("x1").unwrap_or(0.0),
                            down("y1").unwrap_or(0.0),
                        )),
                        Segment::Line(point(
                            across("x2").unwrap_or(0.0),
                            down("y2").unwrap_or(0.0),
                        )),
                    ],
                    _ => path::polygon(
                        element.attr("points").unwrap_or(""),
                        name == "polygon",
                        most,
                    ),
                };
                self.shape(path, &state, matrix);
            }
        }
    }

    fn children(
        &mut self,
        node: NodeId,
        state: &State,
        matrix: Matrix,
        depth: usize,
        referred: bool,
    ) {
        for &child in self.doc.children(node) {
            self.walk(child, state, matrix, depth + 1, referred);
        }
    }

    /// An `<svg>` or `<symbol>` inside the picture, which has a view of its own.
    #[allow(clippy::too_many_arguments)]
    fn viewbox(
        &mut self,
        node: NodeId,
        state: &State,
        matrix: Matrix,
        at: (f32, f32),
        size: (Option<f32>, Option<f32>),
        depth: usize,
        referred: bool,
    ) {
        let Some(element) = self.element(node) else {
            return;
        };
        let own = |name: &str, of: f32| element.attr(name).and_then(|v| measure(v, of));
        let width = size.0.or_else(|| own("width", self.viewport.0));
        let height = size.1.or_else(|| own("height", self.viewport.1));
        let mut matrix = matrix.then_within(Matrix::translate(at.0, at.1));
        let outer = self.viewport;
        if let Some(view) = view_box(element) {
            let aspect = Aspect::parse(element.attr("preserveaspectratio"));
            let width = width.unwrap_or(outer.0);
            let height = height.unwrap_or(outer.1);
            if width <= 0.0 || height <= 0.0 {
                return;
            }
            matrix = matrix.then_within(aspect.place(view, width, height));
            self.viewport = (view[2], view[3]);
        } else {
            self.viewport = (width.unwrap_or(outer.0), height.unwrap_or(outer.1));
        }
        self.children(node, state, matrix, depth, referred);
        self.viewport = outer;
    }

    fn shape(&mut self, path: Vec<Segment>, state: &State, matrix: Matrix) {
        if path.is_empty() || !state.visible || state.opacity <= 0.0 {
            return;
        }
        self.segments += path.len();
        let bounds = bounds(&path);
        let fill = self
            .brush(
                &state.fill,
                state.fill_opacity * state.opacity,
                state,
                bounds,
            )
            .map(|brush| (brush, state.even_odd));
        let stroke = self
            .brush(
                &state.stroke,
                state.stroke_opacity * state.opacity,
                state,
                bounds,
            )
            .filter(|_| state.width > 0.0)
            .map(|brush| Stroke {
                brush,
                width: state.width,
                cap: state.cap,
                join: state.join,
                miter_limit: state.miter_limit,
                dashes: state.dashes.clone(),
                dash_offset: state.dash_offset,
            });
        if fill.is_some() || stroke.is_some() {
            self.shapes.push(Shape {
                path,
                to_view: matrix,
                fill,
                stroke,
            });
        }
    }

    fn brush(
        &mut self,
        paint: &Paint,
        opacity: f32,
        state: &State,
        bounds: [f32; 4],
    ) -> Option<Brush> {
        let solid = |color: Color| {
            let alpha = (f32::from(color.a) * opacity).round().clamp(0.0, 255.0) as u8;
            (alpha > 0).then_some(Brush::Color(Color { a: alpha, ..color }))
        };
        match paint {
            Paint::None => None,
            Paint::Color(color) => solid(*color),
            Paint::Current => solid(state.color),
            Paint::Reference(id, fallback) => match self.gradient(id, state, bounds) {
                Some(Ok(gradient)) => {
                    (opacity > 0.0).then(|| Brush::Gradient(Arc::new(gradient), opacity))
                }
                // A gradient of one stop is that color.
                Some(Err(color)) => solid(color),
                None => fallback.and_then(solid),
            },
        }
    }

    /// The gradient with this id, or the one color it amounts to.
    fn gradient(
        &mut self,
        id: &str,
        state: &State,
        bounds: [f32; 4],
    ) -> Option<Result<Gradient, Color>> {
        let mut node = *self.ids.get(id)?;
        let radial = match self.doc.tag(node)? {
            "lineargradient" => false,
            "radialgradient" => true,
            _ => return None,
        };
        // A gradient may take what it lacks from another.
        let mut chain = Vec::new();
        while chain.len() < 8 {
            let element = self.element(node)?;
            chain.push((node, element));
            match self.referred(element) {
                Some(next) => node = next,
                None => break,
            }
        }
        let attr = |name: &str| chain.iter().find_map(|(_, e)| e.attr(name));

        let mut stops: Vec<(f32, Color)> = Vec::new();
        for &(node, _) in &chain {
            for &child in self.doc.children(node) {
                let Some(stop) = self.element(child).filter(|e| e.name == "stop") else {
                    continue;
                };
                self.visits += 1;
                if stops.len() >= MAX_STOPS || self.visits > MAX_VISITS {
                    break;
                }
                let computed = self.styles.get(child).and_then(|s| s.svg.clone());
                let own = computed
                    .map_or_else(|| SvgStyle::from_attributes(stop), |s| s.as_ref().clone());
                let color = match own.stop_color {
                    Some(Paint::Color(color)) => color,
                    Some(Paint::Current) => state.color,
                    _ => Color::BLACK,
                };
                let alpha = (f32::from(color.a) * own.stop_opacity.unwrap_or(1.0)).round() as u8;
                // Stops may not go backwards.
                let after = stops.last().map_or(0.0, |s| s.0);
                let offset = stop
                    .attr("offset")
                    .and_then(|v| measure(v, 1.0))
                    .unwrap_or(0.0);
                stops.push((offset.clamp(after, 1.0), Color { a: alpha, ..color }));
            }
            if !stops.is_empty() {
                break;
            }
        }
        match stops.len() {
            0 => return None,
            1 => return Some(Err(stops[0].1)),
            _ => {}
        }

        let in_shape = attr("gradientunits") != Some("userSpaceOnUse");
        // In the shape's box, lengths are fractions of it.
        let (width, height) = if in_shape { (1.0, 1.0) } else { self.viewport };
        let length = |name: &str, of: f32, default: f32| {
            attr(name)
                .and_then(|v| measure(v, of))
                .unwrap_or(default * of)
        };
        let line = if radial {
            let center = point(length("cx", width, 0.5), length("cy", height, 0.5));
            let radius = length("r", width.max(height), 0.5);
            Line::Radial(center, radius)
        } else {
            Line::Linear(
                point(length("x1", width, 0.0), length("y1", height, 0.0)),
                point(length("x2", width, 1.0), length("y2", height, 0.0)),
            )
        };
        let mut to_shape = if in_shape {
            let [x, y, w, h] = bounds;
            Matrix::new([w, 0.0, 0.0, h, x, y])
        } else {
            Matrix::IDENTITY
        };
        if let Some(text) = attr("gradienttransform") {
            to_shape = to_shape.then_within(transform(text));
        }
        Some(Ok(Gradient {
            line,
            spread: match attr("spreadmethod") {
                Some("reflect") => Spread::Reflect,
                Some("repeat") => Spread::Repeat,
                _ => Spread::Pad,
            },
            stops,
            to_shape,
        }))
    }
}

/// The box around a path's points, control points included.
fn bounds(path: &[Segment]) -> [f32; 4] {
    let mut low = point(f32::MAX, f32::MAX);
    let mut high = point(f32::MIN, f32::MIN);
    let mut see = |p: &Point| {
        low = point(low.x.min(p.x), low.y.min(p.y));
        high = point(high.x.max(p.x), high.y.max(p.y));
    };
    for segment in path {
        match segment {
            Segment::Move(p) | Segment::Line(p) => see(p),
            Segment::Cubic(a, b, c) => [a, b, c].into_iter().for_each(&mut see),
            Segment::Close => {}
        }
    }
    if low.x > high.x {
        return [0.0; 4];
    }
    [low.x, low.y, high.x - low.x, high.y - low.y]
}

/// The style of each element in a file of its own, from its attributes and any
/// `<style>` in it.
pub(crate) fn file_styles(doc: &Document) -> StyleTree {
    let sheets: Vec<_> = doc
        .descendants(doc.root())
        .filter(|&n| doc.tag(n) == Some("style"))
        .take(32)
        .map(|n| {
            // Some editors wrap their styles for XML.
            let text = doc
                .text_content(n)
                .replace("<![CDATA[", "")
                .replace("]]>", "");
            oxide_css::Stylesheet::parse(&text)
        })
        .collect();
    oxide_style::style_document(doc, &sheets, &oxide_css::MediaContext::default())
}
