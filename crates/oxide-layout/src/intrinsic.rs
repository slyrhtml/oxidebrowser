//! Intrinsic widths: how narrow a box can be made, and how wide it would be if
//! nothing wrapped. Shrink-to-fit sizing needs both.

use oxide_style::{ComputedStyle, ContainerType, FlexDirection, FlexWrap, Float, Length};

use crate::{
    block::{Containing, Context, padding},
    boxes::{BoxContent, LayoutBox},
    floats::Floats,
    inline,
    replaced::{self, replaced_size},
};

impl<'t> Context<'_, 't> {
    /// Minimum and maximum widths of a box's content.
    pub(crate) fn content_widths(&mut self, node: &'t LayoutBox) -> (f32, f32) {
        // A query container asks for no room for what is in it, or what it
        // holds could change the answers that shaped it.
        if node.style.container_type != ContainerType::Normal && !node.style.display.is_table() {
            return (0.0, 0.0);
        }
        // Cached, or nested boxes would be measured over and over.
        let key = std::ptr::from_ref(node);
        if let Some(&widths) = self.widths.get(&key) {
            return widths;
        }
        let measuring = std::mem::replace(&mut self.measuring, true);
        // Floats around the box do not change what it asks for.
        self.floats.push(Floats::default());
        let field = node.control.and_then(|c| c.size);
        let widths = match &node.content {
            // A text field asks for its own width, whatever is typed in it.
            _ if field.is_some() => field.map_or((0.0, 0.0), |size| (size.0, size.0)),
            BoxContent::Replaced(natural) => replaced::widths(&node.style, *natural),
            BoxContent::Inline(items) => inline::widths(self, items, &node.style),
            BoxContent::Blocks(children) if node.style.display.is_table() => {
                self.table_widths(&node.style, children)
            }
            BoxContent::Blocks(children) if node.style.display.is_grid() => {
                self.grid_widths(&node.style, children)
            }
            BoxContent::Blocks(children) if node.style.display.is_flex() => {
                self.flex_widths(&node.style, children)
            }
            BoxContent::Blocks(children) => {
                let (mut narrowest, mut widest): (f32, f32) = (0.0, 0.0);
                // Floats in a run sit side by side when there is room.
                let mut row = 0.0;
                for child in children.iter().filter(|c| !c.style.out_of_flow()) {
                    let (min, max) = self.outer_widths(child);
                    narrowest = narrowest.max(min);
                    if child.style.float == Float::None {
                        widest = widest.max(max);
                        row = 0.0;
                    } else {
                        row += max;
                        widest = widest.max(row);
                    }
                }
                (narrowest, widest)
            }
        };
        self.floats.pop();
        self.measuring = measuring;
        self.widths.insert(key, widths);
        widths
    }

    /// A row's items sit side by side; a column's are stacked.
    fn flex_widths(&mut self, style: &ComputedStyle, children: &'t [LayoutBox]) -> (f32, f32) {
        let flex = style.flex;
        let row = matches!(
            flex.direction,
            FlexDirection::Row | FlexDirection::RowReverse
        );
        let gap = match flex.column_gap {
            Length::Px(px) => px,
            _ => 0.0,
        };
        let (mut narrowest, mut widest): (f32, f32) = (0.0, 0.0);
        let mut count = 0;
        for child in children.iter().filter(|c| !c.style.out_of_flow()) {
            let (min, max) = self.outer_widths(child);
            if row {
                widest += max;
                if flex.wrap == FlexWrap::NoWrap {
                    narrowest += min;
                } else {
                    narrowest = narrowest.max(min);
                }
                count += 1;
            } else {
                narrowest = narrowest.max(min);
                widest = widest.max(max);
            }
        }
        let gaps = f32::from(u16::try_from(count).unwrap_or(u16::MAX).saturating_sub(1)) * gap;
        if flex.wrap == FlexWrap::NoWrap {
            narrowest += gaps;
        }
        (narrowest, widest + gaps)
    }

    /// The content width of a float or `inline-block` in a containing block
    /// `containing` wide.
    pub(crate) fn shrink_to_fit(&mut self, node: &'t LayoutBox, containing: f32) -> f32 {
        let style = &node.style;
        if let BoxContent::Replaced(natural) = node.content {
            let containing = Containing {
                width: containing,
                height: None,
            };
            return replaced_size(style, natural, containing, (None, None)).0;
        }
        let border = style.border_width();
        let padding = padding(style, containing);
        let sides = border.left + border.right + padding.left + padding.right;
        let margin = |m: Option<Length>| m.map_or(0.0, |l| l.resolve(containing));
        let content = |length: Option<Length>| {
            length.map(|l| {
                let px = l.resolve(containing);
                if style.border_box {
                    (px - sides).max(0.0)
                } else {
                    px
                }
            })
        };
        let width = content(style.width).unwrap_or_else(|| {
            let available =
                containing - margin(style.margin.left) - margin(style.margin.right) - sides;
            let (narrowest, widest) = self.content_widths(node);
            available.max(narrowest).min(widest)
        });
        content(style.max_width)
            .map_or(width, |max| width.min(max))
            .max(content(style.min_width).unwrap_or(0.0))
            .max(0.0)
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
        // An image that scales down with its container needs no room at its
        // narrowest, whatever width it was given.
        if matches!(node.content, BoxContent::Replaced(_))
            && style.max_width.is_some_and(Length::has_percent)
        {
            min = 0.0;
        }
        if let Some(limit) = content(style.max_width) {
            (min, max) = (min.min(limit), max.min(limit));
        }
        if let Some(limit) = content(style.min_width) {
            (min, max) = (min.max(limit), max.max(limit));
        }
        (min + sides + margins, max + sides + margins)
    }
}
