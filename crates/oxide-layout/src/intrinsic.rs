//! Intrinsic widths: how narrow a box can be made, and how wide it would be if
//! nothing wrapped. Shrink-to-fit sizing needs both.

use oxide_style::Length;

use crate::{
    block::Context,
    boxes::{BoxContent, LayoutBox},
    inline,
};

impl<'t> Context<'_, 't> {
    /// Minimum and maximum widths of a box's content.
    pub(crate) fn content_widths(&mut self, node: &'t LayoutBox) -> (f32, f32) {
        // Cached, or nested boxes would be measured over and over.
        let key = std::ptr::from_ref(node);
        if let Some(&widths) = self.widths.get(&key) {
            return widths;
        }
        let measuring = std::mem::replace(&mut self.measuring, true);
        let widths = match &node.content {
            BoxContent::Inline(items) => inline::widths(self, items, &node.style),
            BoxContent::Blocks(children) => children
                .iter()
                .filter(|c| !c.style.out_of_flow())
                .fold((0.0, 0.0), |(narrowest, widest): (f32, f32), child| {
                    let (min, max) = self.outer_widths(child);
                    (narrowest.max(min), widest.max(max))
                }),
        };
        self.measuring = measuring;
        self.widths.insert(key, widths);
        widths
    }

    /// The widths a box asks of its container, with padding, border and margin.
    /// Percentages count as `auto` here.
    pub(crate) fn outer_widths(&mut self, node: &'t LayoutBox) -> (f32, f32) {
        let style = &node.style;
        let border = style.border_width();
        let px = |length: Option<Length>| match length {
            Some(Length::Px(px)) => Some(px),
            _ => None,
        };
        let sides = border.left
            + border.right
            + px(Some(style.padding.left)).unwrap_or(0.0)
            + px(Some(style.padding.right)).unwrap_or(0.0);
        let margins = px(style.margin.left).unwrap_or(0.0) + px(style.margin.right).unwrap_or(0.0);
        let content = |length: Option<Length>| {
            px(length).map(|v| {
                if style.border_box {
                    (v - sides).max(0.0)
                } else {
                    v
                }
            })
        };
        let (mut min, mut max) = match content(style.width) {
            Some(width) => (width, width),
            None => self.content_widths(node),
        };
        if let Some(limit) = content(style.max_width) {
            (min, max) = (min.min(limit), max.min(limit));
        }
        if let Some(limit) = content(style.min_width) {
            (min, max) = (min.max(limit), max.max(limit));
        }
        (min + sides + margins, max + sides + margins)
    }
}
