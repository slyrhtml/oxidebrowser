//! Flexible box layout.

use oxide_style::{Align, ComputedStyle, Distribution, FlexDirection, FlexWrap, Length};

use crate::{
    BoxFragment, Rect,
    block::{Containing, Context, padding},
    boxes::LayoutBox,
};

/// A container's content box, with the limits on its height.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Container {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    /// `None` when the content decides.
    pub height: Option<f32>,
    pub min_height: f32,
    pub max_height: f32,
}

struct Item<'t> {
    node: &'t LayoutBox,
    /// Top, right, bottom and left; `None` is `auto`.
    margin: [Option<f32>; 4],
    /// Padding and border along each axis.
    main_sides: f32,
    cross_sides: f32,
    /// Content sizes along the main axis.
    base: f32,
    min: f32,
    max: f32,
    target: f32,
    frozen: bool,
    /// The content width, in a column.
    width: f32,
    /// The border-box size across the line.
    cross: f32,
    /// A forced content height, in a row.
    stretched: Option<f32>,
}

/// Which two margins run along the main axis, and which across it.
#[derive(Clone, Copy)]
struct Axes {
    row: bool,
}

impl Axes {
    fn main(self) -> [usize; 2] {
        if self.row { [3, 1] } else { [0, 2] }
    }

    fn cross(self) -> [usize; 2] {
        if self.row { [0, 2] } else { [3, 1] }
    }
}

impl Item<'_> {
    fn margins(&self, sides: [usize; 2]) -> f32 {
        sides.iter().filter_map(|&i| self.margin[i]).sum()
    }

    fn outer(&self, main: f32, axes: Axes) -> f32 {
        main + self.main_sides + self.margins(axes.main())
    }

    fn clamp(&self, size: f32) -> f32 {
        size.min(self.max).max(self.min).max(0.0)
    }

    fn align(&self, container: &ComputedStyle) -> Align {
        self.node
            .style
            .flex
            .align_self
            .unwrap_or(container.flex.align_items)
    }
}

/// A length as a content size, if it is definite.
fn definite(
    style: &ComputedStyle,
    length: Option<Length>,
    base: Option<f32>,
    sides: f32,
) -> Option<f32> {
    let px = match length? {
        Length::Px(px) => px,
        Length::Percent(percent) => base? * percent / 100.0,
    };
    Some(if style.border_box {
        (px - sides).max(0.0)
    } else {
        px
    })
}

/// Shares a line's free space out by the grow or shrink factors.
fn flexible_lengths(items: &mut [Item<'_>], main: f32, gaps: f32, axes: Axes) {
    let hypothetical: f32 = items.iter().map(|i| i.outer(i.clamp(i.base), axes)).sum();
    let growing = hypothetical + gaps < main;
    let factor = |item: &Item<'_>| {
        let flex = &item.node.style.flex;
        if growing { flex.grow } else { flex.shrink }
    };
    for item in items.iter_mut() {
        let clamped = item.clamp(item.base);
        item.frozen = factor(item) == 0.0
            || (growing && item.base > clamped)
            || (!growing && item.base < clamped);
        item.target = clamped;
    }
    // Each pass freezes at least one item.
    while items.iter().any(|i| !i.frozen) {
        let used: f32 = items
            .iter()
            .map(|i| i.outer(if i.frozen { i.target } else { i.base }, axes))
            .sum();
        let open = || items.iter().filter(|i| !i.frozen);
        let factors: f32 = open().map(factor).sum();
        // Factors adding to less than one share only that much of the space.
        let free = (main - gaps - used) * factors.min(1.0);
        // Shrinking is in proportion to size as well, so small items keep it.
        let weight = |item: &Item<'_>| {
            if growing {
                factor(item)
            } else {
                factor(item) * item.base
            }
        };
        let weights: f32 = open().map(weight).sum();
        let mut violation = 0.0;
        let mut wanted = Vec::with_capacity(items.len());
        for item in items.iter() {
            if item.frozen {
                wanted.push((item.target, 0.0));
                continue;
            }
            let share = if weights > 0.0 {
                free * weight(item) / weights
            } else {
                0.0
            };
            let size = item.base + share;
            let clamped = item.clamp(size);
            violation += clamped - size;
            wanted.push((clamped, clamped - size));
        }
        for (item, (size, off)) in items.iter_mut().zip(wanted) {
            if !item.frozen {
                item.target = size;
                item.frozen =
                    violation.abs() < 0.01 || (violation > 0.0) == (off > 0.0) && off != 0.0;
            }
        }
    }
}

/// Where the first of `count` things goes and the space between them.
fn distribute(how: Distribution, free: f32, count: usize) -> (f32, f32) {
    let n = count as f32;
    match how {
        Distribution::Normal | Distribution::Start => (0.0, 0.0),
        Distribution::End => (free, 0.0),
        Distribution::Center => (free / 2.0, 0.0),
        _ if free <= 0.0 => (0.0, 0.0),
        Distribution::SpaceBetween if count > 1 => (0.0, free / (n - 1.0)),
        Distribution::SpaceBetween => (0.0, 0.0),
        Distribution::SpaceAround => (free / n / 2.0, free / n),
        Distribution::SpaceEvenly => (free / (n + 1.0), free / (n + 1.0)),
    }
}

impl<'t> Context<'_, 't> {
    /// Lays out the items of a flex container. Returns them and the height of
    /// the content.
    pub(crate) fn flex(
        &mut self,
        style: &ComputedStyle,
        children: &'t [LayoutBox],
        area: Container,
    ) -> (Vec<BoxFragment>, f32) {
        let flex = style.flex;
        let axes = Axes {
            row: matches!(
                flex.direction,
                FlexDirection::Row | FlexDirection::RowReverse
            ),
        };
        let reverse = matches!(
            flex.direction,
            FlexDirection::RowReverse | FlexDirection::ColumnReverse
        );
        let row_gap = flex.row_gap.resolve(area.height.unwrap_or(0.0));
        let column_gap = flex.column_gap.resolve(area.width);
        let (main_gap, cross_gap) = if axes.row {
            (column_gap, row_gap)
        } else {
            (row_gap, column_gap)
        };

        let mut items = Vec::with_capacity(children.len());
        for child in children {
            if child.style.out_of_flow() {
                self.defer(child, area.x, area.y);
            } else {
                items.push(self.flex_item(style, child, area, axes));
            }
        }
        items.sort_by_key(|i| i.node.style.flex.order);

        // Break into lines.
        let limit = if axes.row {
            Some(area.width)
        } else {
            area.height
        };
        let mut lines: Vec<Vec<Item<'t>>> = Vec::new();
        let mut used = 0.0;
        for item in items {
            let size = item.outer(item.clamp(item.base), axes);
            let wraps = flex.wrap != FlexWrap::NoWrap
                && limit.is_some_and(|limit| used + main_gap + size > limit + 0.01);
            match lines.last_mut() {
                Some(line) if !wraps => {
                    used += main_gap + size;
                    line.push(item);
                }
                _ => {
                    used = size;
                    lines.push(vec![item]);
                }
            }
        }
        let gaps = |count: usize, gap: f32| count.saturating_sub(1) as f32 * gap;
        // The main size, which in a column may depend on the items.
        let main = limit.unwrap_or_else(|| {
            let content = lines
                .iter()
                .map(|line| {
                    let sum: f32 = line.iter().map(|i| i.outer(i.clamp(i.base), axes)).sum();
                    sum + gaps(line.len(), main_gap)
                })
                .fold(0.0, f32::max);
            content.min(area.max_height).max(area.min_height)
        });

        // Size items along the main axis, then find how big they are across it.
        let containing = Containing {
            width: area.width,
            height: area.height,
        };
        for line in &mut lines {
            let spacing = gaps(line.len(), main_gap);
            flexible_lengths(line, main, spacing, axes);
            for item in line.iter_mut() {
                item.cross = if axes.row {
                    self.probe(item.node, containing, item.target, None)
                } else {
                    item.width + item.cross_sides
                };
            }
        }
        let mut sizes: Vec<f32> = lines
            .iter()
            .map(|line| {
                line.iter()
                    .map(|i| i.cross + i.margins(axes.cross()))
                    .fold(0.0, f32::max)
            })
            .collect();

        // Fit the lines into the cross axis.
        let cross = if axes.row {
            area.height
        } else {
            Some(area.width)
        };
        let mut start = 0.0;
        let mut between = cross_gap;
        if let [only] = sizes.as_mut_slice()
            && flex.wrap == FlexWrap::NoWrap
        {
            *only = match cross {
                Some(cross) => cross,
                None => only.min(area.max_height).max(area.min_height),
            };
        } else {
            let filled: f32 = sizes.iter().sum::<f32>() + gaps(sizes.len(), cross_gap);
            let definite = cross.unwrap_or_else(|| filled.max(area.min_height));
            let free = definite - filled;
            if flex.align_content == Distribution::Normal && free > 0.0 {
                let extra = free / sizes.len().max(1) as f32;
                sizes.iter_mut().for_each(|size| *size += extra);
            } else {
                let (lead, space) = distribute(flex.align_content, free, sizes.len());
                start = lead;
                between += space;
            }
        }
        if flex.wrap == FlexWrap::WrapReverse {
            lines.reverse();
            sizes.reverse();
        }

        let mut fragments = Vec::new();
        let mut across = start;
        for (mut line, size) in lines.into_iter().zip(sizes) {
            for item in &mut line {
                self.stretch(style, item, size, containing, axes);
            }
            let filled: f32 = line.iter().map(|i| i.outer(i.target, axes)).sum::<f32>()
                + gaps(line.len(), main_gap);
            let mut free = main - filled;
            let autos = line
                .iter()
                .flat_map(|i| axes.main().map(|side| i.margin[side]))
                .filter(Option::is_none)
                .count();
            // Auto margins take the free space before justification does.
            if autos > 0 && free > 0.0 {
                let share = free / autos as f32;
                for item in &mut line {
                    for side in axes.main() {
                        item.margin[side].get_or_insert(share);
                    }
                }
                free = 0.0;
            }
            let (lead, space) = distribute(flex.justify_content, free, line.len());
            let mut along = lead;
            for item in line {
                let outer = item.outer(item.target, axes);
                let main_at = if reverse { main - along - outer } else { along };
                let [before, after] = axes.cross();
                let spare = size - item.cross - item.margins(axes.cross());
                let shift = match (item.margin[before], item.margin[after]) {
                    (None, None) => (spare / 2.0).max(0.0),
                    (None, Some(_)) => spare.max(0.0),
                    (Some(_), None) => 0.0,
                    _ => match item.align(style) {
                        Align::End => spare,
                        Align::Center => spare / 2.0,
                        Align::Start | Align::Stretch => 0.0,
                    },
                };
                let cross_at = across + shift;
                let (x, y) = if axes.row {
                    (area.x + main_at, area.y + cross_at)
                } else {
                    (area.x + cross_at, area.y + main_at)
                };
                let (width, height) = if axes.row {
                    (item.target, item.stretched)
                } else {
                    (item.width, Some(item.target))
                };
                let start = self.mark();
                let mut loose = self.lay(item.node, containing, width, height);
                loose.margin = item.margin.map(|m| m.unwrap_or(0.0));
                let mut fragment = self.settle(loose, x, y);
                self.offset_relative(&mut fragment, &item.node.style, containing, start);
                fragments.push(fragment);
                along += outer + main_gap + space;
            }
            across += size + between;
        }
        let height = if axes.row {
            (across - between).max(0.0)
        } else {
            main
        };
        (fragments, height)
    }

    fn flex_item(
        &mut self,
        container: &ComputedStyle,
        node: &'t LayoutBox,
        area: Container,
        axes: Axes,
    ) -> Item<'t> {
        let style = &node.style;
        let border = style.border_width();
        let padding = padding(style, area.width);
        let horizontal = border.left + border.right + padding.left + padding.right;
        let vertical = border.top + border.bottom + padding.top + padding.bottom;
        let margin = [
            style.margin.top,
            style.margin.right,
            style.margin.bottom,
            style.margin.left,
        ]
        .map(|m| m.map(|l| l.resolve(area.width)));
        let basis = style.flex.basis;
        let mut item = Item {
            node,
            margin,
            main_sides: if axes.row { horizontal } else { vertical },
            cross_sides: if axes.row { vertical } else { horizontal },
            base: 0.0,
            min: 0.0,
            max: f32::INFINITY,
            target: 0.0,
            frozen: false,
            width: 0.0,
            cross: 0.0,
            stretched: None,
        };

        if axes.row {
            let size = |length| definite(style, length, Some(area.width), horizontal);
            let (narrowest, widest) = self.content_widths(node);
            let width = size(style.width);
            item.base = size(basis)
                .or(if basis.is_none() { width } else { None })
                .unwrap_or(widest);
            item.max = size(style.max_width).unwrap_or(f32::INFINITY);
            // By default an item is not squeezed below its narrowest.
            item.min = size(style.min_width).unwrap_or_else(|| {
                if style.clips() {
                    0.0
                } else {
                    narrowest.min(width.unwrap_or(f32::INFINITY)).min(item.max)
                }
            });
        } else {
            let across = |length| definite(style, length, Some(area.width), horizontal);
            let auto_margins = margin[1].is_none() || margin[3].is_none();
            let available =
                area.width - margin[1].unwrap_or(0.0) - margin[3].unwrap_or(0.0) - horizontal;
            let width = across(style.width).unwrap_or_else(|| {
                if item.align(container) == Align::Stretch && !auto_margins {
                    available
                } else {
                    let (narrowest, widest) = self.content_widths(node);
                    available.max(narrowest).min(widest)
                }
            });
            item.width = width
                .min(across(style.max_width).unwrap_or(f32::INFINITY))
                .max(across(style.min_width).unwrap_or(0.0))
                .max(0.0);
            let containing = Containing {
                width: area.width,
                height: area.height,
            };
            let content = (self.probe(node, containing, item.width, None) - vertical).max(0.0);
            let size = |length| definite(style, length, area.height, vertical);
            let height = size(style.height);
            item.base = size(basis).or(height).unwrap_or(content);
            item.max = size(style.max_height).unwrap_or(f32::INFINITY);
            item.min = size(style.min_height).unwrap_or_else(|| {
                if style.clips() {
                    0.0
                } else {
                    content.min(height.unwrap_or(f32::INFINITY)).min(item.max)
                }
            });
        }
        item.target = item.clamp(item.base);
        item
    }

    /// Grows an item whose size across the line is `auto` to fill it.
    fn stretch(
        &mut self,
        container: &ComputedStyle,
        item: &mut Item<'t>,
        line: f32,
        containing: Containing,
        axes: Axes,
    ) {
        let style = &item.node.style;
        let auto = if axes.row {
            style.height.is_none()
        } else {
            style.width.is_none()
        };
        let margins = axes.cross().map(|side| item.margin[side]);
        if item.align(container) != Align::Stretch || !auto || margins.contains(&None) {
            return;
        }
        let size = (line - item.margins(axes.cross()) - item.cross_sides).max(0.0);
        let (min, max) = if axes.row {
            (style.min_height, style.max_height)
        } else {
            (style.min_width, style.max_width)
        };
        let base = if axes.row {
            containing.height
        } else {
            Some(containing.width)
        };
        let size = size
            .min(definite(style, max, base, item.cross_sides).unwrap_or(f32::INFINITY))
            .max(definite(style, min, base, item.cross_sides).unwrap_or(0.0));
        item.cross = size + item.cross_sides;
        if axes.row {
            item.stretched = Some(size);
        } else {
            item.width = size;
        }
    }
}

/// The content box of a container as a rectangle and its height limits.
pub(crate) fn container(area: Rect, height: Option<f32>, limits: (f32, f32)) -> Container {
    Container {
        x: area.x,
        y: area.y,
        width: area.width,
        height,
        min_height: limits.0,
        max_height: limits.1,
    }
}
