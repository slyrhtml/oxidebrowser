//! Block formatting.

use std::collections::HashMap;

use oxide_dom::NodeId;
use oxide_style::{ComputedStyle, Edges, Length, Position};

use crate::{
    BoxFragment, Content, Font, Rect, TextMeasurer, TextRun,
    boxes::{BoxContent, LayoutBox},
    inline,
    positioned::Deferred,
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
    Edges {
        top: style.padding.top.resolve(containing_width),
        right: style.padding.right.resolve(containing_width),
        bottom: style.padding.bottom.resolve(containing_width),
        left: style.padding.left.resolve(containing_width),
    }
}

/// Whether the box keeps its children's margins inside it.
fn contains_margins(style: &ComputedStyle) -> bool {
    style.out_of_flow() || style.clips()
}

/// Whether a child's top margin passes through this box's top edge.
fn open_top(style: &ComputedStyle, width: f32) -> bool {
    !contains_margins(style)
        && style.border_width().top == 0.0
        && style.padding.top.resolve(width) == 0.0
}

fn open_bottom(style: &ComputedStyle, width: f32) -> bool {
    !contains_margins(style)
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
            .find(|c| !c.style.out_of_flow())
            .map_or(own, |first| own.join(collapsed_top(first, width))),
        _ => own,
    }
}

fn collapsed_bottom(node: &LayoutBox, width: f32) -> Margin {
    let own = vertical_margin(node.style.margin.bottom, width);
    match &node.content {
        BoxContent::Blocks(children) if open_bottom(&node.style, width) => children
            .iter()
            .rfind(|c| !c.style.out_of_flow())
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
}

/// `'t` is the box tree being laid out.
pub(crate) struct Context<'a, 't> {
    pub measurer: &'a mut dyn TextMeasurer,
    pub anchors: &'a mut Vec<(NodeId, f32)>,
    pub viewport: (f32, f32),
    /// Positioned boxes waiting for their containing block to know its size,
    /// the innermost containing block last.
    pub pending: Vec<Vec<Deferred<'t>>>,
    pub fixed: Vec<Deferred<'t>>,
    /// Set while finding intrinsic widths, when nothing is being placed.
    pub measuring: bool,
    pub widths: HashMap<*const LayoutBox, (f32, f32)>,
}

impl<'a, 't> Context<'a, 't> {
    pub(crate) fn new(
        measurer: &'a mut dyn TextMeasurer,
        anchors: &'a mut Vec<(NodeId, f32)>,
        viewport: (f32, f32),
    ) -> Self {
        Self {
            measurer,
            anchors,
            viewport,
            pending: Vec::new(),
            fixed: Vec::new(),
            measuring: false,
            widths: HashMap::new(),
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
        let width = forced.width.unwrap_or(width).max(0.0);
        // Auto margins share the space a constrained box leaves over.
        let spare = (containing.width - width - sides).max(0.0);
        let left = match (left, right) {
            (None, None) if constrained => spare / 2.0,
            (None, Some(right)) if constrained => (spare - right).max(0.0),
            (left, _) => left.unwrap_or(0.0),
        };

        // A percentage height needs a containing block of known height.
        let definite = |length: Option<Length>| {
            let px = match length? {
                Length::Px(px) => px,
                Length::Percent(percent) => containing.height? * percent / 100.0,
            };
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
        let declared_height = forced.height.or_else(|| definite(style.height));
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

        let establishes = is_root || style.position != Position::Static;
        if establishes {
            self.pending.push(Vec::new());
        }

        let (content, content_height) = match &node.content {
            BoxContent::Inline(items) => {
                let (lines, height) =
                    inline::layout(self, items, style, content_x, content_y, width);
                (Content::Lines(lines), height)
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
                    // The first child's margin may already have been applied
                    // outside this box. The root never collapses with children.
                    let absorbed = first && !is_root && open_top(style, containing.width);
                    first = false;
                    let gap = if absorbed {
                        0.0
                    } else {
                        previous.join(collapsed_top(child, width)).value()
                    };
                    let anchors = self.anchors.len();
                    let mut fragment = self.block(
                        child,
                        content_x,
                        cursor + gap,
                        inner,
                        Forced::default(),
                        false,
                    );
                    cursor = fragment.rect.bottom();
                    previous = collapsed_bottom(child, width);
                    // Relative positioning moves the box but not its place.
                    self.offset_relative(&mut fragment, &child.style, inner, anchors);
                    fragments.push(fragment);
                }
                if is_root || !open_bottom(style, containing.width) {
                    cursor += previous.value();
                }
                (Content::Boxes(fragments), (cursor - content_y).max(0.0))
            }
        };

        let height = limit(declared_height.unwrap_or(content_height));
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
                link: None,
            }
        });

        BoxFragment {
            node: node.node,
            rect,
            style: style.clone(),
            marker,
            content,
            positioned,
        }
    }
}
