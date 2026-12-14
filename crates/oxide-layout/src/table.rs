//! Table layout.

use std::sync::Arc;

use oxide_style::{ComputedStyle, Display, Length, VerticalAlign};

use crate::{
    BoxFragment, Content, Rect,
    block::{Containing, Context, padding},
    boxes::{BoxContent, LayoutBox},
};

/// Most columns a table may have.
const MAX_COLUMNS: usize = 1000;
/// More than any viewport: what a table asks for that wants all there is.
const WIDEST: f32 = 100_000.0;

struct Cell<'t> {
    node: &'t LayoutBox,
    row: usize,
    column: usize,
    columns: usize,
    rows: usize,
}

struct Row<'t> {
    /// `None` if the markup had no row here.
    node: Option<&'t LayoutBox>,
    group: usize,
}

/// A table's boxes arranged into rows and columns.
#[derive(Default)]
struct Grid<'t> {
    captions: Vec<&'t LayoutBox>,
    groups: Vec<Option<&'t LayoutBox>>,
    rows: Vec<Row<'t>>,
    cells: Vec<Cell<'t>>,
    columns: usize,
    /// For each column, how many further rows a cell above still fills.
    held: Vec<usize>,
}

fn boxes(node: &LayoutBox) -> &[LayoutBox] {
    match &node.content {
        BoxContent::Blocks(children) => children,
        BoxContent::Inline(_) | BoxContent::Replaced(_) => &[],
    }
}

fn group_rank(display: Display) -> u8 {
    match display {
        Display::TableHeaderGroup => 0,
        Display::TableFooterGroup => 2,
        _ => 1,
    }
}

impl<'t> Grid<'t> {
    fn new(children: &'t [LayoutBox]) -> Self {
        let mut grid = Self::default();
        // Header groups first and footer groups last, wherever they are.
        let mut parts: Vec<&LayoutBox> = Vec::new();
        for child in children {
            if child.style.out_of_flow() {
                continue;
            }
            if child.style.display == Display::TableCaption {
                grid.captions.push(child);
            } else {
                parts.push(child);
            }
        }
        parts.sort_by_key(|p| group_rank(p.style.display));

        // Rows and stray boxes outside any group share anonymous ones.
        let mut loose_group = false;
        let mut loose_row = false;
        for part in parts {
            match part.style.display {
                Display::TableHeaderGroup | Display::TableRowGroup | Display::TableFooterGroup => {
                    (loose_group, loose_row) = (false, false);
                    let group = grid.group(Some(part));
                    let mut stray_row = false;
                    for child in boxes(part) {
                        if child.style.display == Display::TableRow {
                            stray_row = false;
                            grid.add_row(child, group);
                        } else {
                            grid.stray(child, group, &mut stray_row);
                        }
                    }
                    // A cell cannot span past the end of its group.
                    grid.held.iter_mut().for_each(|h| *h = 0);
                }
                display => {
                    if !loose_group {
                        grid.group(None);
                        loose_group = true;
                    }
                    let group = grid.groups.len() - 1;
                    if display == Display::TableRow {
                        loose_row = false;
                        grid.add_row(part, group);
                    } else {
                        grid.stray(part, group, &mut loose_row);
                    }
                }
            }
        }
        let rows = grid.rows.len();
        for cell in &mut grid.cells {
            cell.rows = cell.rows.min(rows - cell.row);
        }
        grid
    }

    fn group(&mut self, node: Option<&'t LayoutBox>) -> usize {
        self.groups.push(node);
        self.groups.len() - 1
    }

    fn start_row(&mut self, node: Option<&'t LayoutBox>, group: usize) {
        self.held.iter_mut().for_each(|h| *h = h.saturating_sub(1));
        self.rows.push(Row { node, group });
    }

    fn add_row(&mut self, row: &'t LayoutBox, group: usize) {
        self.start_row(Some(row), group);
        for child in boxes(row) {
            if !child.style.out_of_flow() {
                self.add_cell(child);
            }
        }
    }

    /// A box that should have been a cell in a row gets one made for it.
    fn stray(&mut self, node: &'t LayoutBox, group: usize, open: &mut bool) {
        if node.style.out_of_flow() {
            return;
        }
        if !std::mem::replace(open, true) {
            self.start_row(None, group);
        }
        self.add_cell(node);
    }

    fn add_cell(&mut self, node: &'t LayoutBox) {
        let row = self.rows.len() - 1;
        // The first column that no cell above still fills.
        let used = self
            .cells
            .iter()
            .rev()
            .take_while(|c| c.row == row)
            .map(|c| c.column + c.columns)
            .next()
            .unwrap_or(0);
        let mut column = used;
        while self.held.get(column).is_some_and(|&h| h > 0) {
            column += 1;
        }
        if column >= MAX_COLUMNS {
            return;
        }
        let columns = usize::from(node.span.0).min(MAX_COLUMNS - column);
        let rows = usize::from(node.span.1);
        self.columns = self.columns.max(column + columns);
        if self.held.len() < column + columns {
            self.held.resize(column + columns, 0);
        }
        for held in &mut self.held[column..column + columns] {
            *held = rows;
        }
        self.cells.push(Cell {
            node,
            row,
            column,
            columns,
            rows,
        });
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Column {
    min: f32,
    max: f32,
    /// Set by a width in pixels on a cell.
    fixed: bool,
    percent: Option<f32>,
}

/// Padding and border on the left and right.
fn sides(style: &ComputedStyle, containing: f32) -> f32 {
    let border = style.border_width();
    let padding = padding(style, containing);
    border.left + border.right + padding.left + padding.right
}

fn spacing(style: &ComputedStyle) -> (f32, f32) {
    if style.border_collapse {
        (0.0, 0.0)
    } else {
        style.border_spacing
    }
}

/// Raises the total of `part(column)` over some columns to at least `wanted`,
/// sharing the difference in proportion to what each already asks.
fn widen(columns: &mut [Column], wanted: f32, part: impl Fn(&mut Column) -> &mut f32) {
    let have: f32 = columns.iter_mut().map(|c| *part(c)).sum();
    if wanted <= have {
        return;
    }
    let weights: f32 = columns.iter().map(|c| c.max).sum();
    let count = columns.len() as f32;
    for column in columns {
        let share = if weights > 0.0 {
            column.max / weights
        } else {
            1.0 / count
        };
        *part(column) += (wanted - have) * share;
    }
}

/// The width at which every column can have its unwrapped width, those with
/// a percentage being that share of the whole.
fn percentage_width(columns: &[Column]) -> f32 {
    let mut wanted: f32 = columns.iter().map(|c| c.max).sum();
    let (mut share, mut rest) = (0.0_f32, 0.0);
    for column in columns {
        match column.percent {
            Some(percent) if percent > 0.0 => {
                share += percent;
                wanted = wanted.max(column.max * 100.0 / percent);
            }
            _ => rest += column.max,
        }
    }
    if share > 0.0 && rest > 0.0 {
        // With nothing left over for the others, as wide as there is room.
        wanted = wanted.max(if share < 100.0 {
            rest * 100.0 / (100.0 - share)
        } else {
            WIDEST
        });
    }
    wanted.min(WIDEST)
}

/// Divides `width` between the columns.
fn distribute(columns: &[Column], width: f32) -> Vec<f32> {
    let mut widths: Vec<f32> = columns.iter().map(|c| c.min).collect();
    let mut spare = width - widths.iter().sum::<f32>();
    // Percentages are met first, as far as the other columns allow.
    for (column, got) in columns.iter().zip(&mut widths) {
        if let Some(percent) = column.percent {
            let more = (width * percent / 100.0 - *got).clamp(0.0, spare.max(0.0));
            *got += more;
            spare -= more;
        }
    }
    let others = || {
        columns
            .iter()
            .enumerate()
            .filter(|(_, c)| c.percent.is_none())
    };
    // Then each column grows towards its unwrapped width.
    let wanted: f32 = others().map(|(_, c)| (c.max - c.min).max(0.0)).sum();
    if spare > 0.0 && wanted > 0.0 {
        let share = (spare / wanted).min(1.0);
        for (index, column) in others() {
            widths[index] += (column.max - column.min).max(0.0) * share;
        }
        spare -= wanted * share;
    }
    // Anything left goes to columns that did not ask for a width.
    if spare > 0.01 {
        let free = |c: &Column| !c.fixed && c.percent.is_none();
        let any_free = columns.iter().any(free);
        let takes = |c: &Column| !any_free || free(c);
        let weights: f32 = columns.iter().filter(|c| takes(c)).map(|c| c.max).sum();
        let count = columns.iter().filter(|c| takes(c)).count() as f32;
        for (column, got) in columns.iter().zip(&mut widths) {
            if takes(column) {
                *got += if weights > 0.0 {
                    spare * column.max / weights
                } else {
                    spare / count
                };
            }
        }
    }
    widths
}

/// Removes borders that a neighbor already draws, so that shared edges are not
/// doubled. This stands in for the border collapsing model.
pub(crate) fn collapse_borders(table: &mut LayoutBox) {
    let outer = table.style.border_width();
    let (framed_left, framed_top) = (outer.left > 0.0, outer.top > 0.0);
    let mut first_row = true;
    fn rows(node: &mut LayoutBox, visit: &mut impl FnMut(&mut LayoutBox)) {
        if node.style.display == Display::TableRow {
            visit(node);
        } else if let BoxContent::Blocks(children) = &mut node.content {
            children.iter_mut().for_each(|c| rows(c, visit));
        }
    }
    rows(table, &mut |row| {
        if let BoxContent::Blocks(cells) = &mut row.content {
            for (index, cell) in cells.iter_mut().enumerate() {
                let border = cell.style.border;
                let drop_left = (index > 0 || framed_left) && border.right.visible;
                let drop_top = (!first_row || framed_top) && border.bottom.visible;
                if drop_left || drop_top {
                    let style = Arc::make_mut(&mut cell.style);
                    style.border.left.visible &= !drop_left;
                    style.border.top.visible &= !drop_top;
                }
            }
        }
        first_row = false;
    });
}

impl<'t> Context<'_, 't> {
    fn columns(&mut self, grid: &Grid<'t>, spacing: f32) -> Vec<Column> {
        let mut columns = vec![Column::default(); grid.columns];
        let mut spanning = Vec::new();
        for cell in &grid.cells {
            let style = &cell.node.style;
            let (narrowest, widest) = self.content_widths(cell.node);
            let sides = sides(style, 0.0);
            let (mut min, mut max) = (narrowest + sides, widest + sides);
            let (mut fixed, mut percent) = (false, None);
            match style.width {
                Some(Length::Px(px)) => {
                    let px = if style.border_box { px } else { px + sides };
                    max = px.max(min);
                    fixed = true;
                }
                Some(Length::Percent(p)) => percent = Some(p.min(100.0)),
                // A mix of the two has no say in how columns are sized.
                Some(Length::Calc { .. }) | None => {}
            }
            if let Some(Length::Px(px)) = style.min_width {
                min = min.max(px + sides);
                max = max.max(min);
            }
            if cell.columns == 1 {
                let column = &mut columns[cell.column];
                column.min = column.min.max(min);
                column.max = column.max.max(max);
                column.fixed |= fixed;
                column.percent = match (column.percent, percent) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
            } else {
                spanning.push((cell.column, cell.columns, min, max));
            }
        }
        for (start, count, min, max) in spanning {
            let inner = (count - 1) as f32 * spacing;
            widen(&mut columns[start..start + count], min - inner, |c| {
                &mut c.min
            });
            widen(&mut columns[start..start + count], max - inner, |c| {
                &mut c.max
            });
        }
        for column in &mut columns {
            column.max = column.max.max(column.min);
        }
        columns
    }

    /// Minimum and maximum content widths of a table.
    pub(crate) fn table_widths(
        &mut self,
        style: &ComputedStyle,
        children: &'t [LayoutBox],
    ) -> (f32, f32) {
        let grid = Grid::new(children);
        let gap = spacing(style).0;
        let columns = self.columns(&grid, gap);
        let gaps = if columns.is_empty() {
            0.0
        } else {
            (columns.len() + 1) as f32 * gap
        };
        let mut min: f32 = columns.iter().map(|c| c.min).sum::<f32>() + gaps;
        let mut max: f32 = percentage_width(&columns) + gaps;
        for caption in &grid.captions {
            let (narrowest, _) = self.outer_widths(caption);
            min = min.max(narrowest);
            max = max.max(narrowest);
        }
        (min, max)
    }

    /// The content width of a table in a containing block `containing` wide.
    pub(crate) fn table_width(&mut self, node: &'t LayoutBox, containing: f32) -> f32 {
        let style = &node.style;
        let (min, max) = self.content_widths(node);
        let sides = sides(style, containing);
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
        let margin = |m: Option<Length>| m.map_or(0.0, |l| l.resolve(containing));
        let available = containing - margin(style.margin.left) - margin(style.margin.right) - sides;
        let width = content(style.width).unwrap_or_else(|| max.min(available));
        content(style.max_width)
            .map_or(width, |limit| width.min(limit))
            .max(content(style.min_width).unwrap_or(0.0))
            // A table is never narrower than its content can be made.
            .max(min)
    }

    /// Lays out a table's captions and grid in `area`. Returns the boxes and
    /// the height they take.
    pub(crate) fn table(
        &mut self,
        style: &ComputedStyle,
        children: &'t [LayoutBox],
        area: Rect,
    ) -> (Vec<BoxFragment>, f32) {
        for child in children.iter().filter(|c| c.style.out_of_flow()) {
            self.defer(child, area.x, area.y);
        }
        let grid = Grid::new(children);
        let (gap_x, gap_y) = spacing(style);
        let containing = Containing {
            width: area.width,
            height: None,
        };
        let mut fragments = Vec::new();
        let mut y = area.y;
        for caption in &grid.captions {
            let loose = self.lay(
                caption,
                containing,
                self.caption_width(caption, area.width),
                None,
            );
            let tall = loose.fragment.rect.height;
            fragments.push(self.settle(loose, area.x, y));
            y += tall;
        }
        if grid.columns == 0 {
            return (fragments, y - area.y);
        }

        let columns = self.columns(&grid, gap_x);
        let widths = distribute(&columns, area.width - (columns.len() + 1) as f32 * gap_x);
        let mut lefts = Vec::with_capacity(widths.len());
        let mut x = area.x + gap_x;
        for width in &widths {
            lefts.push(x);
            x += width + gap_x;
        }
        let cell_width = |cell: &Cell<'_>| {
            widths[cell.column..cell.column + cell.columns]
                .iter()
                .sum::<f32>()
                + (cell.columns - 1) as f32 * gap_x
        };

        // Row heights come from the cells, tried at their widths.
        let natural: Vec<f32> = grid
            .cells
            .iter()
            .map(|cell| {
                let inner = (cell_width(cell) - sides(&cell.node.style, area.width)).max(0.0);
                self.probe(cell.node, containing, inner, None)
            })
            .collect();
        let mut heights: Vec<f32> = grid
            .rows
            .iter()
            .map(|row| match row.node.and_then(|n| n.style.height) {
                Some(Length::Px(px)) => px,
                _ => 0.0,
            })
            .collect();
        for (cell, &tall) in grid.cells.iter().zip(&natural) {
            if cell.rows == 1 {
                heights[cell.row] = heights[cell.row].max(tall);
            }
        }
        for (cell, &tall) in grid.cells.iter().zip(&natural) {
            if cell.rows > 1 {
                let have: f32 = heights[cell.row..cell.row + cell.rows].iter().sum::<f32>()
                    + (cell.rows - 1) as f32 * gap_y;
                heights[cell.row + cell.rows - 1] += (tall - have).max(0.0);
            }
        }

        y += gap_y;
        let row_width: f32 = widths.iter().sum::<f32>() + (widths.len() - 1) as f32 * gap_x;
        let mut cells = grid.cells.iter().zip(&natural).peekable();
        let mut groups: Vec<(usize, Vec<BoxFragment>)> = Vec::new();
        for (index, row) in grid.rows.iter().enumerate() {
            let mut laid = Vec::new();
            while let Some((cell, &tall)) = cells.next_if(|(c, _)| c.row == index) {
                let style = &cell.node.style;
                let border = style.border_width();
                let padding = padding(style, area.width);
                let height: f32 = heights[index..index + cell.rows].iter().sum::<f32>()
                    + (cell.rows - 1) as f32 * gap_y;
                let inner_width = (cell_width(cell) - sides(style, area.width)).max(0.0);
                let extra = border.top + border.bottom + padding.top + padding.bottom;
                let start = self.mark();
                let loose = self.lay(
                    cell.node,
                    containing,
                    inner_width,
                    Some((height - extra).max(0.0)),
                );
                let mut fragment = self.settle(loose, lefts[cell.column], y);
                let spare = (height - tall).max(0.0);
                let down = match style.vertical_align {
                    VerticalAlign::Middle => spare / 2.0,
                    VerticalAlign::Bottom => spare,
                    VerticalAlign::Top | VerticalAlign::Baseline => 0.0,
                };
                if down > 0.0 {
                    fragment.translate_content(0.0, down);
                    let end = self.mark();
                    self.shift(start, end, 0.0, down);
                }
                laid.push(fragment);
            }
            let rect = Rect {
                x: area.x + gap_x,
                y,
                width: row_width,
                height: heights[index],
            };
            if let Some(id) = row.node.and_then(|n| n.node) {
                self.anchor(id, y);
            }
            let row_box = part(row.node, style, rect, laid);
            match groups.last_mut() {
                Some((group, rows)) if *group == row.group => rows.push(row_box),
                _ => groups.push((row.group, vec![row_box])),
            }
            y += heights[index] + gap_y;
        }
        for (group, rows) in groups {
            let top = rows.first().map_or(y, |r| r.rect.y);
            let rect = Rect {
                x: area.x + gap_x,
                y: top,
                width: row_width,
                height: rows.last().map_or(0.0, |r| r.rect.bottom() - top),
            };
            fragments.push(part(grid.groups[group], style, rect, rows));
        }
        (fragments, y - area.y)
    }

    fn caption_width(&self, caption: &LayoutBox, table: f32) -> f32 {
        (table - sides(&caption.style, table)).max(0.0)
    }
}

/// The box of a row or row group, which carries its background.
fn part(
    node: Option<&LayoutBox>,
    table: &ComputedStyle,
    rect: Rect,
    children: Vec<BoxFragment>,
) -> BoxFragment {
    let style = node.map_or_else(
        || Arc::new(ComputedStyle::inherited(table)),
        |n| n.style.clone(),
    );
    BoxFragment {
        node: node.and_then(|n| n.node),
        generated: None,
        rect,
        style,
        marker: None,
        content: Content::Boxes(children),
        floats: Vec::new(),
        control: None,
        positioned: Vec::new(),
    }
}
