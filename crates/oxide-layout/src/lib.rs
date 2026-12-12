//! Block and inline layout.
//!
//! Coordinates are CSS pixels from the top left of the document. Supported:
//! block flow with margin collapsing between siblings and with parents, the box
//! model, auto margins, width limits, line breaking and list markers. Flexbox,
//! grid, tables, floats and positioning are not implemented.

mod block;
mod boxes;
mod inline;

use std::sync::Arc;

use oxide_dom::{Document, NodeId};
use oxide_style::{Color, ComputedStyle, Decoration, FontFamily, StyleTree};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
}

/// Everything that affects the shape of text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Font {
    pub size: f32,
    pub weight: u16,
    pub italic: bool,
    pub family: FontFamily,
}

impl Font {
    pub(crate) fn of(style: &ComputedStyle) -> Self {
        Self {
            size: style.font_size,
            weight: style.font_weight,
            italic: style.italic,
            family: style.font_family,
        }
    }
}

/// Measures text. The renderer implements this with real fonts, so that what is
/// measured is what gets drawn.
pub trait TextMeasurer {
    /// Advance width of a single line of text.
    fn width(&mut self, text: &str, font: Font) -> f32;
}

/// Text in one style on one line.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    pub x: f32,
    pub baseline: f32,
    pub width: f32,
    pub text: String,
    pub font: Font,
    pub color: Color,
    pub decoration: Decoration,
    /// Background of the enclosing inline element.
    pub background: Color,
    pub visible: bool,
    /// The enclosing `<a href>`.
    pub link: Option<NodeId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub rect: Rect,
    pub runs: Vec<TextRun>,
}

#[derive(Debug)]
pub enum Content {
    Boxes(Vec<BoxFragment>),
    Lines(Vec<Line>),
}

/// A laid-out box.
#[derive(Debug)]
pub struct BoxFragment {
    /// `None` for anonymous boxes.
    pub node: Option<NodeId>,
    /// The border box.
    pub rect: Rect,
    pub style: Arc<ComputedStyle>,
    pub marker: Option<TextRun>,
    pub content: Content,
}

#[derive(Debug)]
pub struct Layout {
    /// `None` if the document renders nothing.
    pub root: Option<BoxFragment>,
    /// Vertical position of each element that has an `id` or `<a name>`.
    pub anchors: Vec<(NodeId, f32)>,
}

/// Lays a styled document out in a viewport of the given width.
pub fn layout(
    doc: &Document,
    styles: &StyleTree,
    viewport_width: f32,
    measurer: &mut dyn TextMeasurer,
) -> Layout {
    let mut anchors = Vec::new();
    let root = boxes::build(doc, styles).map(|tree| {
        block::Context {
            measurer,
            anchors: &mut anchors,
        }
        .root(&tree, viewport_width.max(1.0))
    });
    Layout { root, anchors }
}

#[cfg(test)]
mod tests;
