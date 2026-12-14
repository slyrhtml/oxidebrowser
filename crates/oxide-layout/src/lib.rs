//! Block and inline layout.
//!
//! Coordinates are CSS pixels from the top left of the document. Supported:
//! block flow with margin collapsing between siblings and with parents, the box
//! model, auto margins, size limits, line breaking, list markers, floats,
//! `inline-block`, flexbox, grid, tables, and relative, absolute and fixed
//! positioning.

mod block;
mod boxes;
mod control;
mod flex;
mod floats;
mod grid;
mod inline;
mod intrinsic;
mod positioned;
mod replaced;
mod table;

use std::{collections::HashMap, sync::Arc};

use oxide_dom::{Document, NodeId, forms::FormState};
use oxide_style::{
    Color, ComputedStyle, ContainerSizes, Decoration, FontFamily, PseudoElement, StyleTree,
};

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
    pub target: Option<NodeId>,
}

#[derive(Debug)]
pub struct Line {
    pub rect: Rect,
    pub runs: Vec<TextRun>,
    /// `inline-block` boxes placed in the line.
    pub boxes: Vec<BoxFragment>,
    /// Where the text caret is, if it is on this line.
    pub caret: Option<f32>,
}

/// The natural width and height of each image that has loaded.
pub type ImageSizes = HashMap<NodeId, (f32, f32)>;

#[derive(Debug)]
pub enum Content {
    Boxes(Vec<BoxFragment>),
    Lines(Vec<Line>),
    /// The box is filled by an image, or drawn as a checkbox or radio button.
    Replaced,
}

pub use control::Control;

/// A laid-out box.
#[derive(Debug)]
pub struct BoxFragment {
    /// `None` for anonymous and generated boxes.
    pub node: Option<NodeId>,
    /// For a `::before` or `::after` box, the element it belongs to.
    pub generated: Option<(NodeId, PseudoElement)>,
    /// The border box.
    pub rect: Rect,
    pub style: Arc<ComputedStyle>,
    pub marker: Option<TextRun>,
    pub content: Content,
    /// Set for form controls.
    pub control: Option<Control>,
    /// Floats taken out of this box's content.
    pub floats: Vec<BoxFragment>,
    /// Absolutely and fixed positioned boxes placed against this one.
    pub positioned: Vec<BoxFragment>,
}

impl BoxFragment {
    /// Moves the box and everything in it.
    fn translate(&mut self, dx: f32, dy: f32) {
        self.rect.x += dx;
        self.rect.y += dy;
        self.translate_content(dx, dy);
    }

    /// Moves each box with a transform, taking its contents along. A transform
    /// changes where a box shows, not where anything else goes, so this follows
    /// layout.
    fn transform(&mut self) {
        match &mut self.content {
            Content::Replaced => {}
            Content::Boxes(children) => children.iter_mut().for_each(Self::transform),
            Content::Lines(lines) => lines
                .iter_mut()
                .flat_map(|line| &mut line.boxes)
                .for_each(Self::transform),
        }
        self.floats
            .iter_mut()
            .chain(&mut self.positioned)
            .for_each(Self::transform);
        if let Some(transform) = &self.style.transform {
            let (dx, dy) = transform.offset(self.rect.width, self.rect.height);
            if dx != 0.0 || dy != 0.0 {
                self.translate(dx, dy);
            }
        }
    }

    /// Moves what is in the box, leaving the box itself.
    fn translate_content(&mut self, dx: f32, dy: f32) {
        if let Some(marker) = &mut self.marker {
            marker.x += dx;
            marker.baseline += dy;
        }
        match &mut self.content {
            Content::Replaced => {}
            Content::Boxes(children) => {
                for child in children {
                    child.translate(dx, dy);
                }
            }
            Content::Lines(lines) => {
                for line in lines {
                    line.rect.x += dx;
                    line.rect.y += dy;
                    if let Some(caret) = &mut line.caret {
                        *caret += dx;
                    }
                    for run in &mut line.runs {
                        run.x += dx;
                        run.baseline += dy;
                    }
                    for child in &mut line.boxes {
                        child.translate(dx, dy);
                    }
                }
            }
        }
        for child in self.floats.iter_mut().chain(&mut self.positioned) {
            child.translate(dx, dy);
        }
    }
}

#[derive(Debug)]
pub struct Layout {
    /// `None` if the document renders nothing.
    pub root: Option<BoxFragment>,
    /// Vertical position of each element that has an `id` or `<a name>`.
    pub anchors: Vec<(NodeId, f32)>,
    /// The content size of each query container, for computing styles again.
    /// Height is zero where only the width can be asked about.
    pub containers: ContainerSizes,
}

/// Lays a styled document out in a viewport of the given size.
pub fn layout(
    doc: &Document,
    styles: &StyleTree,
    viewport: (f32, f32),
    images: &ImageSizes,
    forms: &FormState,
    measurer: &mut dyn TextMeasurer,
) -> Layout {
    let mut anchors = Vec::new();
    let mut containers = ContainerSizes::new();
    let tree = boxes::build(doc, styles, images, forms);
    let root = tree.as_ref().map(|tree| {
        let viewport = (viewport.0.max(1.0), viewport.1.max(1.0));
        let mut root =
            block::Context::new(measurer, &mut anchors, &mut containers, viewport).root(tree);
        root.transform();
        root
    });
    Layout {
        root,
        anchors,
        containers,
    }
}

#[cfg(test)]
mod tests;
