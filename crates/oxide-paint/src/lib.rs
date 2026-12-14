//! Turns a layout into a flat list of drawing commands, in painting order.

mod bitmap;
mod frames;
mod gradient;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use oxide_dom::{
    Document, NodeId,
    forms::{ControlKind, control_kind, labelled_control},
};
use oxide_layout::{BoxFragment, Content, Control, Font, Layout, Line, Rect, TextRun};
use oxide_style::{
    Background, BackgroundImage, BackgroundLayer, BackgroundSize, Color, ComputedStyle, Edges,
    Gradient, Position, PseudoElement, StyleTree,
};

pub use bitmap::{Bitmap, Images, Rasterize};
pub use frames::{Frame, FrameKind, Hit, Placement, ScrollOffsets, intersect};
pub use gradient::Ramp;

/// Most different gradient strips made for one page.
const MAX_RAMPS: usize = 2000;
/// Pixels of vector pictures drawn for one page.
const MAX_VECTOR_BYTES: usize = 192 * 1024 * 1024;

/// The color of focus rings and ticked controls.
const ACCENT: Color = Color::rgb(0, 95, 204);
const CONTROL_EDGE: Color = Color::rgb(118, 118, 118);

#[derive(Debug, Clone, PartialEq)]
pub enum DisplayItem {
    Rect {
        rect: Rect,
        color: Color,
        radius: f32,
    },
    Border {
        rect: Rect,
        widths: Edges<f32>,
        colors: Edges<Color>,
        radius: f32,
    },
    Text {
        x: f32,
        baseline: f32,
        width: f32,
        text: String,
        font: Font,
        color: Color,
    },
    /// An image shown within `rect`. One copy of it covers `tile`, and along an
    /// axis that repeats, further copies cover the rest of `rect`.
    Image {
        rect: Rect,
        tile: Rect,
        repeat: [bool; 2],
        bitmap: Arc<Bitmap>,
        /// Set if `bitmap` is the strip of colors of a gradient.
        ramp: Option<Ramp>,
        /// A rectangle and the radius of its corners, outside which nothing
        /// is drawn.
        round: Option<(Rect, f32)>,
    },
    /// The items that follow belong to this frame, or to none.
    Frame(Option<usize>),
    /// Where the scroll position of a scroll frame should be shown.
    ScrollIndicator(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub struct DisplayList {
    /// The color behind the whole page.
    pub canvas: Color,
    pub items: Vec<DisplayItem>,
    /// Clipped, scrolling and fixed regions. Parents come before children.
    pub frames: Vec<Frame>,
    /// What can be clicked, and what covers it, in painting order.
    pub hits: Vec<Hit>,
    /// How far the content reaches.
    pub width: f32,
    pub height: f32,
}

/// Gives the image at an address written in a stylesheet, once it has arrived.
pub type Backgrounds<'a> = dyn FnMut(&str) -> Option<Arc<Bitmap>> + 'a;

pub fn paint(
    doc: &Document,
    styles: &StyleTree,
    layout: &Layout,
    viewport: (f32, f32),
    images: &Images,
    backgrounds: &mut Backgrounds<'_>,
) -> DisplayList {
    // The page background comes from <html>, or failing that <body>, and fills
    // the canvas instead of the element's own box.
    let root = layout.root.as_ref().and_then(|r| r.node);
    let body = root.and_then(|root| {
        doc.children(root)
            .iter()
            .copied()
            .find(|&n| doc.tag(n) == Some("body"))
    });
    let background = |node: Option<NodeId>| {
        let style = node.and_then(|n| styles.get(n))?;
        let images = style
            .background_images
            .as_ref()
            .filter(|i| i.layers().next().is_some());
        (style.background.a > 0 || images.is_some()).then_some((node, style))
    };
    let canvas = background(root).or_else(|| background(body));

    let mut painter = Painter {
        doc,
        images,
        backgrounds,
        list: DisplayList {
            canvas: canvas
                .map(|c| c.1.background)
                .filter(|c| c.a > 0)
                .unwrap_or(Color::WHITE),
            items: Vec::new(),
            frames: Vec::new(),
            hits: Vec::new(),
            width: 0.0,
            height: 0.0,
        },
        canvas_owner: canvas.and_then(|c| c.0),
        // Their overflow applies to the viewport, not to the box.
        viewport_elements: [root, body],
        current: None,
        clips: HashMap::new(),
        ramps: HashMap::new(),
        vectors: HashSet::new(),
        vector_bytes: 0,
    };
    if let Some(root) = &layout.root {
        painter.stacking_context(root, None);
        painter.switch(None);
        if let Some((_, style)) = canvas {
            painter.canvas_images(style, root.rect, viewport);
        }
    }
    painter.list
}

/// A positioned box and the frame it is painted in.
struct Entry<'a> {
    fragment: &'a BoxFragment,
    frame: Option<usize>,
}

impl Entry<'_> {
    fn z(&self) -> i32 {
        self.fragment.style.z_index.unwrap_or(0)
    }
}

struct Painter<'a, 'b> {
    doc: &'a Document,
    images: &'a Images,
    backgrounds: &'a mut Backgrounds<'b>,
    list: DisplayList,
    canvas_owner: Option<NodeId>,
    viewport_elements: [Option<NodeId>; 2],
    /// The frame of the last item emitted.
    current: Option<usize>,
    /// The frame made for each box that has one.
    clips: HashMap<*const BoxFragment, usize>,
    /// The strips made so far, by gradient and tile size.
    ramps: HashMap<(*const Gradient, u32, u32), (Ramp, Arc<Bitmap>)>,
    /// The drawn vector pictures counted so far, and their memory.
    vectors: HashSet<u64>,
    vector_bytes: usize,
}

fn positioned(fragment: &BoxFragment) -> bool {
    // Sticky boxes are laid out as static, so they paint as static too.
    !matches!(fragment.style.position, Position::Static | Position::Sticky)
        || fragment.style.transform.is_some()
}

/// Whether a box keeps what is inside it to itself when boxes are stacked.
fn isolates(fragment: &BoxFragment) -> bool {
    fragment.style.z_index.is_some() || fragment.style.transform.is_some()
}

/// Every box directly inside another, however it is held.
fn inside(fragment: &BoxFragment) -> impl Iterator<Item = &BoxFragment> {
    let (blocks, lines) = match &fragment.content {
        Content::Replaced => (&[][..], &[][..]),
        Content::Boxes(children) => (children.as_slice(), &[][..]),
        Content::Lines(lines) => (&[][..], lines.as_slice()),
    };
    blocks
        .iter()
        .chain(lines.iter().flat_map(|line| &line.boxes))
        .chain(&fragment.floats)
        .chain(&fragment.positioned)
}

/// How far the content of a box reaches, not looking inside boxes that clip.
fn extent(fragment: &BoxFragment, right: &mut f32, bottom: &mut f32) {
    let mut add = |rect: Rect| {
        *right = right.max(rect.right());
        *bottom = bottom.max(rect.bottom());
    };
    if let Content::Lines(lines) = &fragment.content {
        lines.iter().for_each(|line| add(line.rect));
    }
    for child in inside(fragment) {
        add(child.rect);
    }
    for child in inside(fragment).filter(|c| !c.style.clips()) {
        extent(child, right, bottom);
    }
}

impl<'a> Painter<'a, '_> {
    fn switch(&mut self, frame: Option<usize>) {
        if self.current != frame {
            self.current = frame;
            self.list.items.push(DisplayItem::Frame(frame));
        }
    }

    /// Records that content reaches `rect`, so the page can scroll to it.
    fn extend(&mut self, rect: Rect) {
        let rect = match self.current {
            None => rect,
            Some(frame) => match self.list.page_clip(frame) {
                Some(clip) => match intersect(rect, clip) {
                    Some(visible) => visible,
                    None => return,
                },
                None => return,
            },
        };
        self.list.width = self.list.width.max(rect.right());
        self.list.height = self.list.height.max(rect.bottom());
    }

    fn rect(&mut self, rect: Rect, color: Color, radius: f32) {
        if color.a > 0 && rect.width > 0.0 && rect.height > 0.0 {
            self.list.items.push(DisplayItem::Rect {
                rect,
                color,
                radius,
            });
        }
    }

    /// The frame that the content of a box is painted in.
    fn content_frame(&mut self, fragment: &BoxFragment, frame: Option<usize>) -> Option<usize> {
        let style = &fragment.style;
        let clips = style.clips() || fragment.control.is_some_and(|c| c.clips());
        if !clips || self.viewport_elements.contains(&fragment.node) {
            return frame;
        }
        let key = std::ptr::from_ref(fragment);
        if let Some(&made) = self.clips.get(&key) {
            return Some(made);
        }
        let border = style.border_width();
        let inside = Rect {
            x: fragment.rect.x + border.left,
            y: fragment.rect.y + border.top,
            width: (fragment.rect.width - border.left - border.right).max(0.0),
            height: (fragment.rect.height - border.top - border.bottom).max(0.0),
        };
        let scrolls = |overflow| overflow == oxide_style::Overflow::Scroll;
        let kind = match fragment.node {
            Some(node) if scrolls(style.overflow_x) || scrolls(style.overflow_y) => {
                let (mut right, mut bottom) = (inside.x, inside.y);
                extent(fragment, &mut right, &mut bottom);
                let padding_right = style.padding.right.resolve(inside.width);
                let padding_bottom = style.padding.bottom.resolve(inside.width);
                let over = |end: f32, start: f32, size: f32, scrolls: bool| {
                    if scrolls {
                        (end - start - size).max(0.0)
                    } else {
                        0.0
                    }
                };
                FrameKind::Scroll {
                    node,
                    max: [
                        over(
                            right + padding_right,
                            inside.x,
                            inside.width,
                            scrolls(style.overflow_x),
                        ),
                        over(
                            bottom + padding_bottom,
                            inside.y,
                            inside.height,
                            scrolls(style.overflow_y),
                        ),
                    ],
                }
            }
            _ => FrameKind::Clip,
        };
        let made = self.list.frames.len();
        self.list.frames.push(Frame {
            parent: frame,
            rect: inside,
            kind,
        });
        self.clips.insert(key, made);
        Some(made)
    }

    /// The frame for a fixed box, which ignores scrolling and clipping.
    fn fixed_frame(&mut self) -> usize {
        self.list.frames.push(Frame {
            parent: None,
            rect: Rect::default(),
            kind: FrameKind::Fixed,
        });
        self.list.frames.len() - 1
    }

    /// Finds the positioned boxes that paint as part of one stacking context.
    fn collect<'b>(
        &mut self,
        fragment: &'b BoxFragment,
        frame: Option<usize>,
        entries: &mut Vec<Entry<'b>>,
    ) {
        if fragment.style.transparent {
            return;
        }
        let inner = self.content_frame(fragment, frame);
        for child in inside(fragment) {
            if positioned(child) {
                let frame = if child.style.position == Position::Fixed {
                    Some(self.fixed_frame())
                } else {
                    inner
                };
                entries.push(Entry {
                    fragment: child,
                    frame,
                });
                // A box with its own z-index keeps its descendants to itself.
                if !isolates(child) {
                    self.collect(child, frame, entries);
                }
            } else {
                self.collect(child, inner, entries);
            }
        }
    }

    /// Where a box comes in document order.
    fn order(&self, fragment: &BoxFragment) -> Option<(usize, u8)> {
        match fragment.generated {
            Some((node, PseudoElement::Before)) => Some((node.index(), 1)),
            // After everything inside the element.
            Some((mut node, PseudoElement::After)) => {
                while let Some(&last) = self.doc.children(node).last() {
                    node = last;
                }
                Some((node.index(), 2))
            }
            None => fragment.node.map(|node| (node.index(), 0)),
        }
    }

    /// Paints a box and everything that stacks with it.
    fn stacking_context(&mut self, fragment: &BoxFragment, frame: Option<usize>) {
        // Zero opacity hides the whole subtree.
        if fragment.style.transparent {
            return;
        }
        let mut entries = Vec::new();
        self.collect(fragment, frame, &mut entries);
        // Document order within a z-index.
        entries.sort_by_key(|e| (e.z(), self.order(e.fragment)));
        let above = entries.partition_point(|e| e.z() < 0);

        self.background(fragment, frame);
        for entry in &entries[..above] {
            self.positioned(entry);
        }
        self.contents(fragment, frame);
        for entry in &entries[above..] {
            self.positioned(entry);
        }
    }

    fn positioned(&mut self, entry: &Entry<'_>) {
        if isolates(entry.fragment) {
            self.stacking_context(entry.fragment, entry.frame);
        } else if !entry.fragment.style.transparent {
            self.background(entry.fragment, entry.frame);
            self.contents(entry.fragment, entry.frame);
        }
    }

    /// A box's own background and border.
    fn background(&mut self, fragment: &BoxFragment, frame: Option<usize>) {
        let style = &fragment.style;
        self.switch(frame);
        self.extend(fragment.rect);
        if !style.visible {
            return;
        }
        let owns_canvas = fragment.node.is_some() && fragment.node == self.canvas_owner;
        if !owns_canvas && !style.masked {
            self.rect(fragment.rect, style.background, style.border_radius);
            if let Some(background) = &style.background_images {
                // Placed within the padding box, and seen under the border too.
                let widths = style.border_width();
                let area = Rect {
                    x: fragment.rect.x + widths.left,
                    y: fragment.rect.y + widths.top,
                    width: fragment.rect.width - widths.left - widths.right,
                    height: fragment.rect.height - widths.top - widths.bottom,
                };
                let round = rounded(fragment);
                self.background_images(background, area, fragment.rect, round);
            }
        }
        self.border(fragment);
        if fragment.control.is_some_and(|c| c.focused) {
            self.focus_ring(fragment.rect, style.border_radius);
        }
        // A link or control that is a box is clickable all over. A positioned
        // box with a background hides what is under it from clicks. A click on
        // a generated box is a click on its element.
        let owner = fragment.node.or(fragment.generated.map(|(node, _)| node));
        let own_target = owner.filter(|&n| self.is_target(n));
        let covers = style.background.a > 0 || style.background_images.is_some();
        if own_target.is_some() || (positioned(fragment) && covers) {
            self.list.hits.push(Hit {
                rect: fragment.rect,
                frame,
                target: self.enclosing_target(owner),
            });
        }
    }

    /// Whether clicking the element does something.
    fn is_target(&self, node: NodeId) -> bool {
        let Some(element) = self.doc.element(node) else {
            return false;
        };
        let acts = match element.name.as_str() {
            "a" => element.attr("href").is_some(),
            "label" => labelled_control(self.doc, node).is_some(),
            _ => control_kind(self.doc, node).is_some(),
        };
        acts || self.doc.hears_clicks(node)
    }

    fn enclosing_target(&self, node: Option<NodeId>) -> Option<NodeId> {
        let mut node = node;
        while let Some(current) = node {
            if self.is_target(current) {
                return Some(current);
            }
            node = self.doc.parent(current);
        }
        None
    }

    /// Everything inside a box that is not positioned: the backgrounds of the
    /// blocks, then floats, then text, so no block covers a float or text.
    fn contents(&mut self, fragment: &BoxFragment, frame: Option<usize>) {
        self.block_backgrounds(fragment, frame);
        self.floats(fragment, frame);
        self.text(fragment, frame);
    }

    /// A float or `inline-block`, painted whole.
    fn whole(&mut self, fragment: &BoxFragment, frame: Option<usize>) {
        if !positioned(fragment) && !fragment.style.transparent {
            self.background(fragment, frame);
            self.contents(fragment, frame);
        }
    }

    fn floats(&mut self, fragment: &BoxFragment, frame: Option<usize>) {
        let inner = self.content_frame(fragment, frame);
        for float in &fragment.floats {
            self.whole(float, inner);
        }
        if let Content::Boxes(children) = &fragment.content {
            for child in children {
                if !positioned(child) && !child.style.transparent {
                    self.floats(child, inner);
                }
            }
        }
    }

    fn block_backgrounds(&mut self, fragment: &BoxFragment, frame: Option<usize>) {
        let inner = self.content_frame(fragment, frame);
        if let Content::Boxes(children) = &fragment.content {
            for child in children {
                if !positioned(child) && !child.style.transparent {
                    self.background(child, inner);
                    self.block_backgrounds(child, inner);
                }
            }
        }
    }

    fn text(&mut self, fragment: &BoxFragment, frame: Option<usize>) {
        if let Some(marker) = &fragment.marker {
            self.switch(frame);
            self.run(marker);
        }
        let inner = self.content_frame(fragment, frame);
        match &fragment.content {
            Content::Replaced => match fragment.control {
                Some(control) => self.check(fragment, control, inner),
                None => self.image(fragment, inner),
            },
            Content::Boxes(children) => {
                for child in children {
                    if !positioned(child) && !child.style.transparent {
                        self.text(child, inner);
                    }
                }
            }
            Content::Lines(lines) => {
                for line in lines {
                    self.switch(inner);
                    self.extend(line.rect);
                    // All backgrounds first, so none covers a neighbor's text.
                    for run in line.runs.iter().filter(|r| r.visible) {
                        self.rect(text_box(run), run.background, 0.0);
                    }
                    for run in &line.runs {
                        if let Some(target) = run.target.filter(|_| run.visible) {
                            self.list.hits.push(Hit {
                                rect: text_box(run),
                                frame: inner,
                                target: Some(target),
                            });
                        }
                        self.run(run);
                    }
                    for atomic in &line.boxes {
                        self.whole(atomic, inner);
                    }
                    if let Some(x) = line.caret.filter(|_| fragment.style.visible) {
                        self.caret(x, line, fragment.style.color);
                    }
                }
            }
        }
        if fragment
            .control
            .is_some_and(|c| c.kind == ControlKind::Select)
            && fragment.style.visible
            && !fragment.style.plain
        {
            self.arrow(fragment, frame);
        }
        if let Some(made) = inner.filter(|_| inner != frame)
            && matches!(self.list.frames[made].kind, FrameKind::Scroll { .. })
        {
            self.switch(frame);
            self.list.items.push(DisplayItem::ScrollIndicator(made));
        }
    }

    fn focus_ring(&mut self, rect: Rect, radius: f32) {
        let widths = Edges {
            top: 2.0,
            right: 2.0,
            bottom: 2.0,
            left: 2.0,
        };
        let colors = Edges {
            top: ACCENT,
            right: ACCENT,
            bottom: ACCENT,
            left: ACCENT,
        };
        self.list.items.push(DisplayItem::Border {
            rect: inset(rect, -2.0),
            widths,
            colors,
            radius: radius + 2.0,
        });
    }

    fn caret(&mut self, x: f32, line: &Line, color: Color) {
        let rect = Rect {
            x,
            y: line.rect.y + 1.0,
            width: 1.0,
            height: (line.rect.height - 2.0).max(1.0),
        };
        self.rect(rect, color, 0.0);
    }

    /// A checkbox or radio button.
    fn check(&mut self, fragment: &BoxFragment, control: Control, frame: Option<usize>) {
        if !fragment.style.visible {
            return;
        }
        self.switch(frame);
        let rect = fragment.rect;
        let radio = control.kind == ControlKind::Radio;
        let round = |r: Rect, corner: f32| if radio { r.width / 2.0 } else { corner };
        let fill = if control.disabled {
            Color::rgb(176, 176, 176)
        } else {
            ACCENT
        };
        if !control.checked {
            let edge = if control.disabled { fill } else { CONTROL_EDGE };
            self.rect(rect, edge, round(rect, 2.0));
            let inner = inset(rect, 1.0);
            self.rect(inner, Color::WHITE, round(inner, 1.0));
            return;
        }
        self.rect(rect, fill, round(rect, 2.0));
        if radio {
            let ring = inset(rect, 2.0);
            self.rect(ring, Color::WHITE, ring.width / 2.0);
            let dot = inset(rect, 3.5);
            self.rect(dot, fill, dot.width / 2.0);
        } else {
            self.list.items.push(DisplayItem::Text {
                x: rect.x + rect.width * 0.12,
                baseline: rect.y + rect.height * 0.82,
                width: rect.width * 0.8,
                text: "✓".to_owned(),
                font: Font {
                    size: rect.height * 0.85,
                    weight: 700,
                    italic: false,
                    family: fragment.style.font_family,
                },
                color: Color::WHITE,
            });
        }
    }

    /// The mark that says a box drops down.
    fn arrow(&mut self, fragment: &BoxFragment, frame: Option<usize>) {
        let style = &fragment.style;
        self.switch(frame);
        self.list.items.push(DisplayItem::Text {
            x: fragment.rect.right() - 14.0,
            baseline: fragment.rect.y + fragment.rect.height / 2.0 + style.font_size * 0.3,
            width: 10.0,
            text: "▾".to_owned(),
            font: Font {
                size: style.font_size,
                weight: 400,
                italic: false,
                family: style.font_family,
            },
            color: style.color,
        });
    }

    fn image(&mut self, fragment: &BoxFragment, frame: Option<usize>) {
        let style = &fragment.style;
        let Some(bitmap) = fragment.node.and_then(|n| self.images.get(&n)) else {
            return;
        };
        if !style.visible {
            return;
        }
        // It fills the content box, inside the border and padding.
        let border = style.border_width();
        let pad = |length: oxide_style::Length| length.resolve(fragment.rect.width);
        let left = border.left + pad(style.padding.left);
        let top = border.top + pad(style.padding.top);
        let rect = Rect {
            x: fragment.rect.x + left,
            y: fragment.rect.y + top,
            width: fragment.rect.width - left - border.right - pad(style.padding.right),
            height: fragment.rect.height - top - border.bottom - pad(style.padding.bottom),
        };
        if rect.width > 0.0 && rect.height > 0.0 {
            let bitmap = bitmap.clone();
            let Some(bitmap) = self.drawn(&bitmap, rect) else {
                return;
            };
            self.switch(frame);
            self.list.items.push(DisplayItem::Image {
                rect,
                tile: rect,
                repeat: [false; 2],
                bitmap,
                ramp: None,
                round: rounded(fragment),
            });
        }
    }

    /// The layers of a background placed by `area` and clipped to `bounds`,
    /// the bottom one first.
    fn background_images(
        &mut self,
        background: &Background,
        area: Rect,
        bounds: Rect,
        round: Option<(Rect, f32)>,
    ) {
        for layer in background.layers().rev() {
            let (tile, bitmap, ramp) = match layer.image {
                BackgroundImage::Url(url) => {
                    let Some(bitmap) = (self.backgrounds)(url) else {
                        continue;
                    };
                    let natural = (bitmap.natural.0 as f32, bitmap.natural.1 as f32);
                    let Some(tile) = tile(&layer, area, Some(natural)) else {
                        continue;
                    };
                    let Some(bitmap) = self.drawn(&bitmap, tile) else {
                        continue;
                    };
                    (tile, bitmap, None)
                }
                BackgroundImage::Gradient(gradient) => {
                    let Some(tile) = tile(&layer, area, None) else {
                        continue;
                    };
                    let Some((ramp, bitmap)) = self.ramp(gradient, tile) else {
                        continue;
                    };
                    (tile, bitmap, Some(ramp))
                }
            };
            // Along an axis that does not repeat, there is only the one copy.
            let mut rect = bounds;
            if !layer.repeat[0] {
                let left = rect.x.max(tile.x);
                rect.width = rect.right().min(tile.right()) - left;
                rect.x = left;
            }
            if !layer.repeat[1] {
                let top = rect.y.max(tile.y);
                rect.height = rect.bottom().min(tile.bottom()) - top;
                rect.y = top;
            }
            if rect.width > 0.0 && rect.height > 0.0 {
                self.list.items.push(DisplayItem::Image {
                    rect,
                    tile,
                    repeat: layer.repeat,
                    bitmap,
                    ramp,
                    round,
                });
            }
        }
    }

    /// The pixels of an image shown at the size of `rect`. A page's vector
    /// pictures stop being drawn once together they take too much memory.
    fn drawn(&mut self, bitmap: &Arc<Bitmap>, rect: Rect) -> Option<Arc<Bitmap>> {
        if !bitmap.is_vector() {
            return Some(bitmap.clone());
        }
        if self.vector_bytes >= MAX_VECTOR_BYTES {
            return None;
        }
        let drawn = bitmap.sized(rect.width, rect.height);
        if self.vectors.insert(drawn.id()) {
            self.vector_bytes += drawn.rgba.len();
        }
        Some(drawn)
    }

    fn ramp(&mut self, gradient: &Gradient, tile: Rect) -> Option<(Ramp, Arc<Bitmap>)> {
        let key = (
            std::ptr::from_ref(gradient),
            tile.width.to_bits(),
            tile.height.to_bits(),
        );
        if let Some(made) = self.ramps.get(&key) {
            return Some(made.clone());
        }
        if self.ramps.len() >= MAX_RAMPS {
            return None;
        }
        let (ramp, pixels) = gradient::ramp(gradient, tile.width, tile.height);
        let size = (gradient::RAMP_WIDTH, 1);
        let bitmap = Arc::new(Bitmap::new(size.0, size.1, size, pixels));
        self.ramps.insert(key, (ramp, bitmap.clone()));
        Some((ramp, bitmap))
    }

    /// The page's own background images, which go under everything and reach
    /// as far as the page or the viewport does.
    fn canvas_images(&mut self, style: &ComputedStyle, root: Rect, viewport: (f32, f32)) {
        let Some(background) = &style.background_images else {
            return;
        };
        let canvas = Rect {
            x: 0.0,
            y: 0.0,
            width: self.list.width.max(viewport.0),
            height: self.list.height.max(viewport.1),
        };
        let painted = self.list.items.len();
        self.background_images(background, root, canvas, None);
        let added = self.list.items.len() - painted;
        self.list.items.rotate_right(added);
    }

    fn border(&mut self, fragment: &BoxFragment) {
        let style = &fragment.style;
        let widths = style.border_width();
        if widths == Edges::default() {
            return;
        }
        let color = |c: Option<Color>| c.unwrap_or(style.color);
        self.list.items.push(DisplayItem::Border {
            rect: fragment.rect,
            widths,
            colors: Edges {
                top: color(style.border.top.color),
                right: color(style.border.right.color),
                bottom: color(style.border.bottom.color),
                left: color(style.border.left.color),
            },
            radius: style.border_radius,
        });
    }

    fn run(&mut self, run: &TextRun) {
        if !run.visible || run.color.a == 0 {
            return;
        }
        self.extend(text_box(run));
        self.list.items.push(DisplayItem::Text {
            x: run.x,
            baseline: run.baseline,
            width: run.width,
            text: run.text.clone(),
            font: run.font,
            color: run.color,
        });
        let thickness = (run.font.size / 14.0).max(1.0);
        let mut line = |y: f32| {
            self.rect(
                Rect {
                    x: run.x,
                    y,
                    width: run.width,
                    height: thickness,
                },
                run.color,
                0.0,
            );
        };
        if run.decoration.underline {
            line(run.baseline + run.font.size * 0.1);
        }
        if run.decoration.line_through {
            line(run.baseline - run.font.size * 0.28);
        }
    }
}

/// The corners to cut an image to, if the box has rounded ones.
fn rounded(fragment: &BoxFragment) -> Option<(Rect, f32)> {
    let radius = fragment.style.border_radius;
    (radius > 0.0).then_some((fragment.rect, radius))
}

/// Where the first copy of a background image goes. A gradient has no size of
/// its own, `natural`, and takes the area's.
fn tile(layer: &BackgroundLayer<'_>, area: Rect, natural: Option<(f32, f32)>) -> Option<Rect> {
    let (width, height) = natural.unwrap_or((area.width, area.height));
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let (across, down) = (area.width / width, area.height / height);
    let size = match layer.size {
        BackgroundSize::Cover => (width * across.max(down), height * across.max(down)),
        BackgroundSize::Contain => (width * across.min(down), height * across.min(down)),
        BackgroundSize::Fixed([w, h]) => {
            let w = w.map(|w| w.resolve(area.width));
            let h = h.map(|h| h.resolve(area.height));
            match (w, h) {
                (Some(w), Some(h)) => (w, h),
                // The other side keeps an image's shape.
                (Some(w), None) => (w, natural.map_or(height, |_| height * w / width)),
                (None, Some(h)) => (natural.map_or(width, |_| width * h / height), h),
                (None, None) => (width, height),
            }
        }
    };
    (size.0 > 0.0 && size.1 > 0.0).then(|| Rect {
        // A percentage lines up that point of the image with that of the area.
        x: area.x + layer.position[0].resolve(area.width - size.0),
        y: area.y + layer.position[1].resolve(area.height - size.1),
        width: size.0,
        height: size.1,
    })
}

fn inset(rect: Rect, by: f32) -> Rect {
    Rect {
        x: rect.x + by,
        y: rect.y + by,
        width: (rect.width - 2.0 * by).max(0.0),
        height: (rect.height - 2.0 * by).max(0.0),
    }
}

/// The area a run of text occupies, from its ascent to its descent.
fn text_box(run: &TextRun) -> Rect {
    Rect {
        x: run.x,
        y: run.baseline - run.font.size * 0.85,
        width: run.width,
        height: run.font.size * 1.1,
    }
}

#[cfg(test)]
mod tests;
