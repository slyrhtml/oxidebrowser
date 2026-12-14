//! Block formatting.

use std::collections::HashMap;

use oxide_dom::NodeId;
use oxide_style::{
    Clear, ComputedStyle, ContainerSizes, ContainerType, Edges, Float, Length, Position, TextAlign,
};

use crate::{
    BoxFragment, Content, Font, Rect, TextMeasurer, TextRun,
    boxes::{BoxContent, LayoutBox},
    control, flex,
    floats::Floats,
    inline,
    positioned::Deferred,
    replaced::replaced_size,
};

/// A set of adjoining margins: the largest positive plus the most negative.
#[derive(Debug, Clone, Copy, Default)]
struct Margin {
    positive: f32,
    negative: f32,
}

impl Margin {
    fn new(value: f32) -> Self {
        Self {
            positive: value.max(0.0),
            negative: value.min(0.0),
        }
    }

    fn join(self, other: Self) -> Self {
        Self {
            positive: self.positive.max(other.positive),
            negative: self.negative.min(other.negative),
        }
    }

    fn value(self) -> f32 {
        self.positive + self.negative
    }
}

fn vertical_margin(length: Option<Length>, containing_width: f32) -> Margin {
    Margin::new(length.map_or(0.0, |l| l.resolve(containing_width)))
}

pub(crate) fn padding(style: &ComputedStyle, containing_width: f32) -> Edges<f32> {
    // `calc()` can come out negative, which padding cannot be.
    let side = |length: Length| length.resolve(containing_width).max(0.0);
    Edges {
        top: side(style.padding.top),
        right: side(style.padding.right),
        bottom: side(style.padding.bottom),
        left: side(style.padding.left),
    }
}

/// How far the parent's alignment moves a child box of this width to the
/// right.
fn placement(parent: &ComputedStyle, child: &ComputedStyle, width: f32, room: f32) -> f32 {
    let (Some(left), Some(right)) = (child.margin.left, child.margin.right) else {
        return 0.0;
    };
    if !parent.align_blocks {
        return 0.0;
    }
    let spare = room - width - left.resolve(room) - right.resolve(room);
    match parent.text_align {
        TextAlign::Left => 0.0,
        TextAlign::Center => spare.max(0.0) / 2.0,
        TextAlign::Right => spare.max(0.0),
    }
}

/// Whether a box takes part in margin collapsing and block stacking.
fn in_flow(node: &LayoutBox) -> bool {
    !node.style.out_of_flow() && node.style.float == Float::None
}

/// Whether a child's top margin passes through this box's top edge.
fn open_top(style: &ComputedStyle, width: f32) -> bool {
    !style.establishes_context()
        && style.border_width().top == 0.0
        && style.padding.top.resolve(width) == 0.0
}

fn open_bottom(style: &ComputedStyle, width: f32) -> bool {
    !style.establishes_context()
        && style.border_width().bottom == 0.0
        && style.padding.bottom.resolve(width) == 0.0
        && !matches!(style.height, Some(Length::Px(_)))
        && style.min_height.is_none()
}

fn collapsed_top(node: &LayoutBox, width: f32) -> Margin {
    let own = vertical_margin(node.style.margin.top, width);
    match &node.content {
        BoxContent::Blocks(children) if open_top(&node.style, width) => children
            .iter()
            .find(|c| in_flow(c))
            .map_or(own, |first| own.join(collapsed_top(first, width))),
        _ => own,
    }
}

fn collapsed_bottom(node: &LayoutBox, width: f32) -> Margin {
    let own = vertical_margin(node.style.margin.bottom, width);
    match &node.content {
        BoxContent::Blocks(children) if open_bottom(&node.style, width) => children
            .iter()
            .rfind(|c| in_flow(c))
            .map_or(own, |last| own.join(collapsed_bottom(last, width))),
        _ => own,
    }
}

/// The space a box is laid out in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Containing {
    pub width: f32,
    /// `None` when the height depends on the content.
    pub height: Option<f32>,
}

/// Content sizes decided by the caller, replacing what the style says.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Forced {
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// Laid out apart from its surroundings, as a float or flex item is.
    pub isolated: bool,
}

/// A box, its width, and the width and height of its containing block.
pub(crate) type ProbeKey = (*const LayoutBox, u32, u32, Option<u32>);

/// `'t` is the box tree being laid out.
pub(crate) struct Context<'a, 't> {
    pub measurer: &'a mut dyn TextMeasurer,
    pub anchors: &'a mut Vec<(NodeId, f32)>,
    pub containers: &'a mut ContainerSizes,
    pub viewport: (f32, f32),
    /// Positioned boxes waiting for their containing block to know its size,
    /// the innermost containing block last.
    pub pending: Vec<Vec<Deferred<'t>>>,
    pub fixed: Vec<Deferred<'t>>,
    /// The floats of each open block formatting context, innermost last.
    pub floats: Vec<Floats>,
    /// Set while finding intrinsic widths, when nothing is being placed.
    pub measuring: bool,
    pub widths: HashMap<*const LayoutBox, (f32, f32)>,
    /// Heights of trial layouts, by box and the widths tried.
    pub probes: HashMap<ProbeKey, f32>,
}

impl<'a, 't> Context<'a, 't> {
    pub(crate) fn new(
        measurer: &'a mut dyn TextMeasurer,
        anchors: &'a mut Vec<(NodeId, f32)>,
        containers: &'a mut ContainerSizes,
        viewport: (f32, f32),
    ) -> Self {
        Self {
            measurer,
            anchors,
            containers,
            viewport,
            pending: Vec::new(),
            fixed: Vec::new(),
            floats: Vec::new(),
            measuring: false,
            widths: HashMap::new(),
            probes: HashMap::new(),
        }
    }

    pub(crate) fn anchor(&mut self, node: NodeId, y: f32) {
        if !self.measuring {
            self.anchors.push((node, y));
        }
    }

    pub(crate) fn root(mut self, root: &'t LayoutBox) -> BoxFragment {
        let (width, height) = self.viewport;
        let containing = Containing {
            width,
            height: Some(height),
        };
        let top = vertical_margin(root.style.margin.top, width).value();
        let mut fragment = self.block(root, 0.0, top, containing, Forced::default(), true);
        self.place_fixed(&mut fragment);
        fragment
    }

    /// Lays out a box whose border box starts at height `y`, inside a
    /// containing block starting at `x`.
    pub(crate) fn block(
        &mut self,
        node: &'t LayoutBox,
        x: f32,
        y: f32,
        containing: Containing,
        forced: Forced,
        is_root: bool,
    ) -> BoxFragment {
        let style = &node.style;
        let border = style.border_width();
        let padding = padding(style, containing.width);
        let sides = border.left + border.right + padding.left + padding.right;
        let extra = padding.top + padding.bottom + border.top + border.bottom;

        // Turns a declared width into a content width.
        let content_of = |length: Length| {
            let declared = length.resolve(containing.width);
            let extra = if style.border_box { sides } else { 0.0 };
            (declared - extra).max(0.0)
        };
        let margin = |l: Option<Length>| l.map(|l| l.resolve(containing.width));
        let (left, right) = (margin(style.margin.left), margin(style.margin.right));
        // A table is as wide as its columns ask.
        let columns = (forced.width.is_none() && style.display.is_table())
            .then(|| self.table_width(node, containing.width));
        // A text field has a size of its own too, but does not keep proportion.
        let field = node.control.and_then(|c| c.size);
        // An image brings its own size, in proportion unless both are set.
        let image = match node.content {
            BoxContent::Replaced(natural) => Some(replaced_size(
                style,
                natural,
                containing,
                (forced.width, forced.height),
            )),
            _ => None,
        };
        let available = containing.width - left.unwrap_or(0.0) - right.unwrap_or(0.0) - sides;
        let mut width = style.width.map_or(available, content_of);
        let mut constrained = style.width.is_some();
        if let Some(max) = style.max_width.map(content_of)
            && width > max
        {
            width = max;
            constrained = true;
        }
        if let Some(min) = style.min_width.map(content_of)
            && width < min
        {
            width = min;
            constrained = true;
        }
        let own = field.filter(|_| style.width.is_none()).map(|size| size.0);
        constrained |= columns.is_some() || image.is_some() || field.is_some();
        let width = forced
            .width
            .or(columns)
            .or(image.map(|size| size.0))
            .or(own)
            .unwrap_or(width)
            .max(0.0);
        // Auto margins share the space a constrained box leaves over.
        let spare = (containing.width - width - sides).max(0.0);
        let left = match (left, right) {
            (None, None) if constrained => spare / 2.0,
            (None, Some(right)) if constrained => (spare - right).max(0.0),
            (left, _) => left.unwrap_or(0.0),
        };

        // A percentage height needs a containing block of known height.
        let definite = |length: Option<Length>| {
            let px = length?.resolve_in(containing.height)?;
            Some(if style.border_box {
                (px - extra).max(0.0)
            } else {
                px
            })
        };
        let limit = |height: f32| {
            definite(style.max_height)
                .map_or(height, |max| height.min(max))
                .max(definite(style.min_height).unwrap_or(0.0))
        };
        let declared_height = forced
            .height
            .or(image.map(|size| size.1))
            .or_else(|| definite(style.height))
            .or(field.map(|size| size.1));
        let inner = Containing {
            width,
            height: declared_height.map(limit),
        };

        let border_x = x + left;
        let content_x = border_x + border.left + padding.left;
        let content_y = y + border.top + padding.top;
        if let Some(id) = node.node {
            self.anchor(id, y);
        }

        // A transformed box also holds the positioned boxes inside it, so that
        // they move with it.
        let establishes =
            is_root || style.position != Position::Static || style.transform.is_some();
        if establishes {
            self.pending.push(Vec::new());
        }
        let own_floats = is_root || forced.isolated || style.establishes_context();
        if own_floats {
            self.floats.push(Floats::default());
        }
        let mut floated = Vec::new();

        let (content, content_height) = match &node.content {
            BoxContent::Replaced(_) => (Content::Replaced, 0.0),
            BoxContent::Inline(items) => {
                let area = Rect {
                    x: content_x,
                    y: content_y,
                    width,
                    height: 0.0,
                };
                let (lines, height) = inline::layout(self, items, style, area, inner, &mut floated);
                (Content::Lines(lines), height)
            }
            BoxContent::Blocks(children) if style.display.is_table() => {
                let area = Rect {
                    x: content_x,
                    y: content_y,
                    width,
                    height: 0.0,
                };
                let (fragments, height) = self.table(style, children, area);
                (Content::Boxes(fragments), height)
            }
            BoxContent::Blocks(children) if style.display.is_flex() || style.display.is_grid() => {
                let area = Rect {
                    x: content_x,
                    y: content_y,
                    width,
                    height: 0.0,
                };
                let limits = (
                    definite(style.min_height).unwrap_or(0.0),
                    definite(style.max_height).unwrap_or(f32::INFINITY),
                );
                let area = flex::container(area, inner.height, limits);
                let (fragments, height) = if style.display.is_grid() {
                    self.grid(style, children, area)
                } else {
                    self.flex(style, children, area)
                };
                (Content::Boxes(fragments), height)
            }
            BoxContent::Blocks(children) => {
                let mut fragments = Vec::with_capacity(children.len());
                let mut cursor = content_y;
                let mut previous = Margin::default();
                let mut first = true;
                for child in children {
                    if child.style.out_of_flow() {
                        self.defer(child, content_x, cursor + previous.value());
                        continue;
                    }
                    if child.style.float != Float::None {
                        let top = cursor + previous.value();
                        floated.push(self.float(child, content_x, top, inner));
                        continue;
                    }
                    // The first child's margin may already have been applied
                    // outside this box. The root never collapses with children.
                    let absorbed =
                        first && !is_root && !forced.isolated && open_top(style, containing.width);
                    first = false;
                    let gap = if absorbed {
                        0.0
                    } else {
                        previous.join(collapsed_top(child, width)).value()
                    };
                    let mut top = cursor + gap;
                    let mut left = content_x;
                    let mut room = inner;
                    if let Some(floats) = self.floats.last() {
                        if child.style.clear != Clear::None {
                            top = floats.below(child.style.clear).map_or(top, |b| top.max(b));
                        }
                        // A box with its own context sits beside floats
                        // rather than under them.
                        if child.style.establishes_context() && child.style.width.is_none() {
                            (left, room.width) =
                                floats.range(top, 1.0, content_x, content_x + width);
                        }
                    }
                    let start = self.mark();
                    let mut fragment = self.block(child, left, top, room, Forced::default(), false);
                    // `<center>` and `align` move narrower boxes over, unless
                    // their own margins say where they go.
                    let dx = placement(style, &child.style, fragment.rect.width, room.width);
                    if dx > 0.0 {
                        fragment.translate(dx, 0.0);
                        let end = self.mark();
                        self.shift(start, end, dx, 0.0);
                    }
                    cursor = fragment.rect.bottom();
                    previous = collapsed_bottom(child, width);
                    // Relative positioning moves the box but not its place.
                    self.offset_relative(&mut fragment, &child.style, inner, start);
                    fragments.push(fragment);
                }
                if is_root || forced.isolated || !open_bottom(style, containing.width) {
                    cursor += previous.value();
                }
                (Content::Boxes(fragments), (cursor - content_y).max(0.0))
            }
        };

        // A box with its own context grows to hold its floats.
        let content_height = match own_floats.then(|| self.floats.pop()).flatten() {
            Some(floats) => floats
                .bottom()
                .map_or(content_height, |b| content_height.max(b - content_y)),
            None => content_height,
        };
        // A size container is as tall as it would be with nothing in it.
        let asked_for = match style.container_type {
            ContainerType::Size => 0.0,
            _ => content_height,
        };
        let height = limit(declared_height.unwrap_or(asked_for));
        if let Some(id) = node.node
            && !self.measuring
            && style.container_type != ContainerType::Normal
        {
            // The last time a box is laid out is where it stays.
            let asked_height = match style.container_type {
                ContainerType::Size => height,
                _ => 0.0,
            };
            self.containers.insert(id, (width, asked_height));
        }
        let content = match (content, node.control) {
            (Content::Lines(mut lines), Some(control)) => {
                let area = Rect {
                    x: content_x,
                    y: content_y,
                    width,
                    height,
                };
                control::place(&mut lines, control, area, content_height);
                Content::Lines(lines)
            }
            (content, _) => content,
        };
        let rect = Rect {
            x: border_x,
            y,
            width: width + sides,
            height: height + extra,
        };

        let positioned = if establishes {
            let waiting = self.pending.pop().unwrap_or_default();
            // With no positioned ancestor, the viewport is the containing block.
            let block = if is_root && style.position == Position::Static {
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: self.viewport.0,
                    height: self.viewport.1,
                }
            } else {
                Rect {
                    x: rect.x + border.left,
                    y: rect.y + border.top,
                    width: width + padding.left + padding.right,
                    height: height + padding.top + padding.bottom,
                }
            };
            waiting
                .into_iter()
                .map(|deferred| self.absolute(deferred, block))
                .collect()
        } else {
            Vec::new()
        };

        let marker = node.marker.as_ref().map(|text| {
            let font = Font::of(style);
            let marker_width = self.measurer.width(text, font);
            let line_height = style.line_height_px();
            TextRun {
                x: content_x - marker_width - 0.5 * style.font_size,
                baseline: content_y + inline::baseline_offset(style.font_size, line_height),
                width: marker_width,
                text: text.clone(),
                font,
                color: style.color,
                decoration: Default::default(),
                background: oxide_style::Color::TRANSPARENT,
                visible: style.visible,
                target: None,
            }
        });

        BoxFragment {
            node: node.node,
            generated: node.generated,
            rect,
            style: style.clone(),
            marker,
            content,
            control: node.control,
            floats: floated,
            positioned,
        }
    }
}
