//! Turns a layout into a flat list of drawing commands, in painting order.

use oxide_dom::{Document, NodeId};
use oxide_layout::{BoxFragment, Content, Font, Layout, Rect, TextRun};
use oxide_style::{Color, Edges, StyleTree};

#[derive(Debug, Clone, PartialEq)]
pub enum DisplayItem {
    Rect {
        rect: Rect,
        color: Color,
        radius: f32,
    },
    Border {
        rect: Rect,
        widths: Edges<f32>,
        colors: Edges<Color>,
        radius: f32,
    },
    Text {
        x: f32,
        baseline: f32,
        width: f32,
        text: String,
        font: Font,
        color: Color,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct DisplayList {
    /// The color behind the whole page.
    pub canvas: Color,
    pub items: Vec<DisplayItem>,
    /// Clickable areas and the `<a>` element each belongs to.
    pub links: Vec<(Rect, NodeId)>,
    /// How far the content reaches.
    pub width: f32,
    pub height: f32,
}

pub fn paint(doc: &Document, styles: &StyleTree, layout: &Layout) -> DisplayList {
    // The page background comes from <html>, or failing that <body>, and fills
    // the canvas instead of the element's own box.
    let root = layout.root.as_ref().and_then(|r| r.node);
    let body = root.and_then(|root| {
        doc.children(root)
            .iter()
            .copied()
            .find(|&n| doc.tag(n) == Some("body"))
    });
    let background = |node: Option<NodeId>| {
        node.and_then(|n| styles.get(n))
            .map(|s| s.background)
            .filter(|c| c.a > 0)
            .map(|c| (node, c))
    };
    let canvas = background(root).or_else(|| background(body));

    let mut painter = Painter {
        list: DisplayList {
            canvas: canvas.map_or(Color::WHITE, |c| c.1),
            items: Vec::new(),
            links: Vec::new(),
            width: 0.0,
            height: 0.0,
        },
        canvas_owner: canvas.and_then(|c| c.0),
    };
    if let Some(root) = &layout.root {
        painter.fragment(root);
    }
    painter.list
}

struct Painter {
    list: DisplayList,
    canvas_owner: Option<NodeId>,
}

impl Painter {
    fn extend(&mut self, rect: Rect) {
        self.list.width = self.list.width.max(rect.right());
        self.list.height = self.list.height.max(rect.bottom());
    }

    fn rect(&mut self, rect: Rect, color: Color, radius: f32) {
        if color.a > 0 && rect.width > 0.0 && rect.height > 0.0 {
            self.list.items.push(DisplayItem::Rect {
                rect,
                color,
                radius,
            });
        }
    }

    fn fragment(&mut self, fragment: &BoxFragment) {
        let style = &fragment.style;
        // Zero opacity hides the whole subtree.
        if style.transparent {
            return;
        }
        self.extend(fragment.rect);
        if style.visible {
            if fragment.node.is_none() || fragment.node != self.canvas_owner {
                self.rect(fragment.rect, style.background, style.border_radius);
            }
            self.border(fragment);
        }
        if let Some(marker) = &fragment.marker {
            self.run(marker);
        }
        match &fragment.content {
            Content::Boxes(children) => {
                for child in children {
                    self.fragment(child);
                }
            }
            Content::Lines(lines) => {
                for line in lines {
                    self.extend(line.rect);
                    // All backgrounds first, so none covers a neighbor's text.
                    for run in line.runs.iter().filter(|r| r.visible) {
                        self.rect(text_box(run), run.background, 0.0);
                    }
                    for run in &line.runs {
                        if let Some(link) = run.link.filter(|_| run.visible) {
                            self.list.links.push((text_box(run), link));
                        }
                        self.run(run);
                    }
                }
            }
        }
    }

    fn border(&mut self, fragment: &BoxFragment) {
        let style = &fragment.style;
        let widths = style.border_width();
        if widths == Edges::default() {
            return;
        }
        let color = |c: Option<Color>| c.unwrap_or(style.color);
        self.list.items.push(DisplayItem::Border {
            rect: fragment.rect,
            widths,
            colors: Edges {
                top: color(style.border.top.color),
                right: color(style.border.right.color),
                bottom: color(style.border.bottom.color),
                left: color(style.border.left.color),
            },
            radius: style.border_radius,
        });
    }

    fn run(&mut self, run: &TextRun) {
        if !run.visible || run.color.a == 0 {
            return;
        }
        self.extend(text_box(run));
        self.list.items.push(DisplayItem::Text {
            x: run.x,
            baseline: run.baseline,
            width: run.width,
            text: run.text.clone(),
            font: run.font,
            color: run.color,
        });
        let thickness = (run.font.size / 14.0).max(1.0);
        let mut line = |y: f32| {
            self.rect(
                Rect {
                    x: run.x,
                    y,
                    width: run.width,
                    height: thickness,
                },
                run.color,
                0.0,
            );
        };
        if run.decoration.underline {
            line(run.baseline + run.font.size * 0.1);
        }
        if run.decoration.line_through {
            line(run.baseline - run.font.size * 0.28);
        }
    }
}

/// The area a run of text occupies, from its ascent to its descent.
fn text_box(run: &TextRun) -> Rect {
    Rect {
        x: run.x,
        y: run.baseline - run.font.size * 0.85,
        width: run.width,
        height: run.font.size * 1.1,
    }
}
