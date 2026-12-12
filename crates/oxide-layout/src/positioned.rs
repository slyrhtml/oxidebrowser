//! Relative, absolute and fixed positioning.

use oxide_style::{ComputedStyle, Length, Position};

use crate::{
    BoxFragment, Rect,
    block::{Containing, Context, Forced, padding},
    boxes::LayoutBox,
    floats::Mark,
};

/// A positioned box waiting to be placed.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Deferred<'t> {
    node: &'t LayoutBox,
    /// Where it would have been in normal flow.
    x: f32,
    y: f32,
}

impl Deferred<'_> {
    pub(crate) fn shift(&mut self, dx: f32, dy: f32) {
        self.x += dx;
        self.y += dy;
    }
}

fn resolve(length: Option<Length>, base: f32) -> Option<f32> {
    length.map(|l| l.resolve(base))
}

/// One axis of an absolutely positioned box. All lengths are border-box sizes
/// or margins along that axis.
struct Axis {
    start: Option<f32>,
    end: Option<f32>,
    margin_start: Option<f32>,
    margin_end: Option<f32>,
}

impl Axis {
    /// Where the border box begins.
    fn place(&self, origin: f32, extent: f32, size: f32, fallback: f32) -> f32 {
        match (self.start, self.end) {
            (Some(start), end) => {
                // Auto margins center a box pinned on both sides.
                let margin = match (self.margin_start, self.margin_end, end) {
                    (None, None, Some(end)) => ((extent - start - end - size) / 2.0).max(0.0),
                    (margin, _, _) => margin.unwrap_or(0.0),
                };
                origin + start + margin
            }
            (None, Some(end)) => origin + extent - end - self.margin_end.unwrap_or(0.0) - size,
            (None, None) => fallback + self.margin_start.unwrap_or(0.0),
        }
    }

    /// Space left for the box between the edges that are set.
    fn available(&self, extent: f32) -> f32 {
        extent
            - self.start.unwrap_or(0.0)
            - self.end.unwrap_or(0.0)
            - self.margin_start.unwrap_or(0.0)
            - self.margin_end.unwrap_or(0.0)
    }
}

impl<'t> Context<'_, 't> {
    /// Remembers a positioned box, with its static position.
    pub(crate) fn defer(&mut self, node: &'t LayoutBox, x: f32, y: f32) {
        if self.measuring {
            return;
        }
        let deferred = Deferred { node, x, y };
        if node.style.position == Position::Fixed {
            self.fixed.push(deferred);
        } else if let Some(waiting) = self.pending.last_mut() {
            waiting.push(deferred);
        }
    }

    /// Fixed boxes are placed against the viewport and held by the root.
    pub(crate) fn place_fixed(&mut self, root: &mut BoxFragment) {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: self.viewport.0,
            height: self.viewport.1,
        };
        let mut next = 0;
        // Laying one out can find more.
        while let Some(&deferred) = self.fixed.get(next) {
            next += 1;
            let fragment = self.absolute(deferred, viewport);
            root.positioned.push(fragment);
        }
    }

    /// Sizes and places an absolutely positioned box in `block`.
    pub(crate) fn absolute(&mut self, deferred: Deferred<'t>, block: Rect) -> BoxFragment {
        let Deferred { node, x, y } = deferred;
        let style = &node.style;
        let border = style.border_width();
        let padding = padding(style, block.width);
        let sides = border.left + border.right + padding.left + padding.right;
        let extra = border.top + border.bottom + padding.top + padding.bottom;
        let horizontal = Axis {
            start: resolve(style.offsets.left, block.width),
            end: resolve(style.offsets.right, block.width),
            margin_start: resolve(style.margin.left, block.width),
            margin_end: resolve(style.margin.right, block.width),
        };
        let vertical = Axis {
            start: resolve(style.offsets.top, block.height),
            end: resolve(style.offsets.bottom, block.height),
            margin_start: resolve(style.margin.top, block.width),
            margin_end: resolve(style.margin.bottom, block.width),
        };

        let content = |length: Option<Length>, base: f32, edges: f32| {
            resolve(length, base).map(|v| {
                if style.border_box {
                    (v - edges).max(0.0)
                } else {
                    v
                }
            })
        };
        let width = content(style.width, block.width, sides).unwrap_or_else(|| {
            let available = horizontal.available(block.width) - sides;
            if horizontal.start.is_some() && horizontal.end.is_some() {
                available
            } else {
                // Shrink to fit.
                let (narrowest, widest) = self.content_widths(node);
                available.max(narrowest).min(widest)
            }
        });
        let width = content(style.max_width, block.width, sides)
            .map_or(width, |max| width.min(max))
            .max(content(style.min_width, block.width, sides).unwrap_or(0.0))
            .max(0.0);
        let height = content(style.height, block.height, extra).or_else(|| {
            (vertical.start.is_some() && vertical.end.is_some())
                .then(|| (vertical.available(block.height) - extra).max(0.0))
        });

        // Lay it out at the origin, then move it into place.
        let start = self.mark();
        let containing = Containing {
            width: block.width,
            height: Some(block.height),
        };
        let forced = Forced {
            width: Some(width),
            height,
            isolated: false,
        };
        let mut fragment = self.block(node, 0.0, 0.0, containing, forced, false);
        let end = self.mark();
        let to_x = horizontal.place(block.x, block.width, fragment.rect.width, x);
        let to_y = vertical.place(block.y, block.height, fragment.rect.height, y);
        let (dx, dy) = (to_x - fragment.rect.x, to_y - fragment.rect.y);
        fragment.translate(dx, dy);
        self.shift(start, end, dx, dy);
        fragment
    }

    /// Applies `position: relative` to a box already in its place. `start` was
    /// taken before it was laid out.
    pub(crate) fn offset_relative(
        &mut self,
        fragment: &mut BoxFragment,
        style: &ComputedStyle,
        containing: Containing,
        start: Mark,
    ) {
        if style.position != Position::Relative {
            return;
        }
        let offsets = style.offsets;
        // A percentage of an unknown height counts as `auto`.
        let vertical = |length: Option<Length>| match length? {
            Length::Px(px) => Some(px),
            Length::Percent(percent) => Some(containing.height? * percent / 100.0),
        };
        let dx = resolve(offsets.left, containing.width)
            .or_else(|| resolve(offsets.right, containing.width).map(|v| -v))
            .unwrap_or(0.0);
        let dy = vertical(offsets.top)
            .or_else(|| vertical(offsets.bottom).map(|v| -v))
            .unwrap_or(0.0);
        fragment.translate(dx, dy);
        let end = self.mark();
        self.shift(start, end, dx, dy);
    }
}
