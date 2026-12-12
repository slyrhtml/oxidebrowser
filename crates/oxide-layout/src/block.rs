//! Block formatting.

use oxide_dom::NodeId;
use oxide_style::{ComputedStyle, Edges, Length};

use crate::{
    BoxFragment, Content, Font, Rect, TextMeasurer, TextRun,
    boxes::{BoxContent, LayoutBox},
    inline,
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

fn padding(style: &ComputedStyle, containing_width: f32) -> Edges<f32> {
    Edges {
        top: style.padding.top.resolve(containing_width),
        right: style.padding.right.resolve(containing_width),
        bottom: style.padding.bottom.resolve(containing_width),
        left: style.padding.left.resolve(containing_width),
    }
}

/// Whether a child's top margin passes through this box's top edge.
fn open_top(style: &ComputedStyle, width: f32) -> bool {
    style.border_width().top == 0.0 && style.padding.top.resolve(width) == 0.0
}

fn open_bottom(style: &ComputedStyle, width: f32) -> bool {
    style.border_width().bottom == 0.0
        && style.padding.bottom.resolve(width) == 0.0
        && !matches!(style.height, Some(Length::Px(_)))
        && style.min_height.is_none()
}

fn collapsed_top(node: &LayoutBox, width: f32) -> Margin {
    let own = vertical_margin(node.style.margin.top, width);
    match &node.content {
        BoxContent::Blocks(children) if open_top(&node.style, width) => children
            .first()
            .map_or(own, |first| own.join(collapsed_top(first, width))),
        _ => own,
    }
}

fn collapsed_bottom(node: &LayoutBox, width: f32) -> Margin {
    let own = vertical_margin(node.style.margin.bottom, width);
    match &node.content {
        BoxContent::Blocks(children) if open_bottom(&node.style, width) => children
            .last()
            .map_or(own, |last| own.join(collapsed_bottom(last, width))),
        _ => own,
    }
}

pub(crate) struct Context<'a> {
    pub measurer: &'a mut dyn TextMeasurer,
    pub anchors: &'a mut Vec<(NodeId, f32)>,
}

impl Context<'_> {
    pub(crate) fn root(&mut self, root: &LayoutBox, width: f32) -> BoxFragment {
        let top = vertical_margin(root.style.margin.top, width).value();
        self.block(root, 0.0, top, width, true)
    }

    /// Lays out a box whose border box starts at height `y`, inside a
    /// containing block starting at `x`.
    fn block(
        &mut self,
        node: &LayoutBox,
        x: f32,
        y: f32,
        containing: f32,
        is_root: bool,
    ) -> BoxFragment {
        let style = &node.style;
        let border = style.border_width();
        let padding = padding(style, containing);
        let sides = border.left + border.right + padding.left + padding.right;

        // Turns a declared width into a content width.
        let content_of = |length: Length| {
            let declared = length.resolve(containing);
            let extra = if style.border_box { sides } else { 0.0 };
            (declared - extra).max(0.0)
        };
        let margin = |l: Option<Length>| l.map(|l| l.resolve(containing));
        let (left, right) = (margin(style.margin.left), margin(style.margin.right));
        let available = containing - left.unwrap_or(0.0) - right.unwrap_or(0.0) - sides;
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
        let width = width.max(0.0);
        // Auto margins share the space a constrained box leaves over.
        let spare = (containing - width - sides).max(0.0);
        let left = match (left, right) {
            (None, None) if constrained => spare / 2.0,
            (None, Some(right)) if constrained => (spare - right).max(0.0),
            (left, _) => left.unwrap_or(0.0),
        };

        let border_x = x + left;
        let content_x = border_x + border.left + padding.left;
        let content_y = y + border.top + padding.top;
        if let Some(id) = node.node {
            self.anchors.push((id, y));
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
                for (index, child) in children.iter().enumerate() {
                    // The first child's margin may already have been applied
                    // outside this box. The root never collapses with children.
                    let absorbed = index == 0 && !is_root && open_top(style, containing);
                    let gap = if absorbed {
                        0.0
                    } else {
                        previous.join(collapsed_top(child, width)).value()
                    };
                    let fragment = self.block(child, content_x, cursor + gap, width, false);
                    cursor = fragment.rect.bottom();
                    previous = collapsed_bottom(child, width);
                    fragments.push(fragment);
                }
                if is_root || !open_bottom(style, containing) {
                    cursor += previous.value();
                }
                (Content::Boxes(fragments), (cursor - content_y).max(0.0))
            }
        };

        // Percentage heights need a definite containing height, which block
        // flow does not provide here, so they behave as `auto`.
        let extra = padding.top + padding.bottom + border.top + border.bottom;
        let fixed = |length: Option<Length>| match length {
            Some(Length::Px(px)) if style.border_box => Some((px - extra).max(0.0)),
            Some(Length::Px(px)) => Some(px),
            _ => None,
        };
        let height = fixed(style.height)
            .unwrap_or(content_height)
            .max(fixed(style.min_height).unwrap_or(0.0));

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
            rect: Rect {
                x: border_x,
                y,
                width: width + sides,
                height: height + extra,
            },
            style: style.clone(),
            marker,
            content,
        }
    }
}
