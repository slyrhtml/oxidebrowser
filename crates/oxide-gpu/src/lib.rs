//! Draws Oxide display lists with wgpu.
//!
//! Boxes are instanced quads with rounded corners; text is shaped by
//! cosmic-text and drawn from a glyph atlas. All boxes are drawn before all
//! text, which is correct for normal flow (the only flow layout produces).

mod quads;
mod text;

use oxide_layout::Rect;
use oxide_paint::{DisplayItem, DisplayList};
use oxide_style::Color;

use quads::{Quad, Quads};
use text::TextPainter;

pub use text::TextEngine;

/// Where and how a page is drawn.
#[derive(Debug, Clone, Copy)]
pub struct PageView {
    /// Top left of the page area in physical pixels.
    pub origin: [f32; 2],
    /// Size of the page area in physical pixels.
    pub size: [f32; 2],
    /// Physical pixels per CSS pixel.
    pub scale: f32,
    /// Top left of the visible part, in CSS pixels.
    pub scroll: [f32; 2],
}

impl PageView {
    fn to_pixels(self, rect: Rect) -> [f32; 4] {
        [
            self.origin[0] + (rect.x - self.scroll[0]) * self.scale,
            self.origin[1] + (rect.y - self.scroll[1]) * self.scale,
            rect.width * self.scale,
            rect.height * self.scale,
        ]
    }

    /// The part of the document that can be seen.
    fn visible(self) -> Rect {
        Rect {
            x: self.scroll[0],
            y: self.scroll[1],
            width: self.size[0] / self.scale,
            height: self.size[1] / self.scale,
        }
    }
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

pub struct PageRenderer {
    quads: Quads,
    text: TextPainter,
    /// The page area in whole pixels, clipped to the target.
    scissor: Option<[u32; 4]>,
}

impl PageRenderer {
    /// `format` must not be an sRGB format: colors are written as authored.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        Self {
            quads: Quads::new(device, format),
            text: TextPainter::new(device, queue, format),
            scissor: None,
        }
    }

    /// Uploads what is visible of `list`. Call before [`render`](Self::render).
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        fonts: &mut TextEngine,
        list: &DisplayList,
        view: PageView,
        target: [u32; 2],
    ) -> Result<(), String> {
        let clip = |v: f32, max: u32| (v.max(0.0).round() as u32).min(max);
        let (left, top) = (
            clip(view.origin[0], target[0]),
            clip(view.origin[1], target[1]),
        );
        let (right, bottom) = (
            clip(view.origin[0] + view.size[0], target[0]),
            clip(view.origin[1] + view.size[1], target[1]),
        );
        self.scissor =
            (right > left && bottom > top).then(|| [left, top, right - left, bottom - top]);
        if self.scissor.is_none() {
            return Ok(());
        }

        let visible = view.visible();
        let mut quads = vec![Quad::fill(
            [view.origin[0], view.origin[1], view.size[0], view.size[1]],
            list.canvas,
            0.0,
        )];
        let mut runs = Vec::new();
        for item in &list.items {
            match item {
                DisplayItem::Rect {
                    rect,
                    color,
                    radius,
                } if overlaps(*rect, visible) => {
                    quads.push(Quad::fill(
                        view.to_pixels(*rect),
                        *color,
                        radius * view.scale,
                    ));
                }
                DisplayItem::Border {
                    rect,
                    widths,
                    colors,
                    radius,
                } if overlaps(*rect, visible) => {
                    border(&mut quads, view, *rect, *widths, *colors, *radius);
                }
                DisplayItem::Text {
                    x,
                    baseline,
                    width,
                    text,
                    font,
                    color,
                } => {
                    // Generous bounds, so glyphs that overhang are kept.
                    let bounds = Rect {
                        x: x - font.size,
                        y: baseline - font.size * 1.5,
                        width: width + font.size * 2.0,
                        height: font.size * 2.5,
                    };
                    if overlaps(bounds, visible) {
                        runs.push(text::Run {
                            x: *x,
                            baseline: *baseline,
                            text,
                            font: *font,
                            color: *color,
                        });
                    }
                }
                _ => {}
            }
        }
        self.quads.prepare(device, queue, &quads, target);
        self.text.prepare(
            device,
            queue,
            fonts,
            &runs,
            view,
            [left, top, right, bottom],
            target,
        )
    }

    pub fn render(&self, pass: &mut wgpu::RenderPass<'_>) -> Result<(), String> {
        let Some([x, y, width, height]) = self.scissor else {
            return Ok(());
        };
        pass.set_scissor_rect(x, y, width, height);
        self.quads.render(pass);
        self.text.render(pass)
    }

    /// Frees glyphs that the last frame did not use.
    pub fn trim(&mut self) {
        self.text.trim();
    }
}

fn border(
    quads: &mut Vec<Quad>,
    view: PageView,
    rect: Rect,
    widths: oxide_style::Edges<f32>,
    colors: oxide_style::Edges<Color>,
    radius: f32,
) {
    // A rounded border is one ring, so it takes a single width and color.
    if radius > 0.0 {
        let width = widths.top.max(widths.left);
        quads.push(Quad::ring(
            view.to_pixels(rect),
            colors.top,
            radius * view.scale,
            width * view.scale,
        ));
        return;
    }
    let inner_height = (rect.height - widths.top - widths.bottom).max(0.0);
    let sides = [
        (rect.x, rect.y, rect.width, widths.top, colors.top),
        (
            rect.x,
            rect.bottom() - widths.bottom,
            rect.width,
            widths.bottom,
            colors.bottom,
        ),
        (
            rect.x,
            rect.y + widths.top,
            widths.left,
            inner_height,
            colors.left,
        ),
        (
            rect.right() - widths.right,
            rect.y + widths.top,
            widths.right,
            inner_height,
            colors.right,
        ),
    ];
    for (x, y, width, height, color) in sides {
        if width > 0.0 && height > 0.0 {
            let side = Rect {
                x,
                y,
                width,
                height,
            };
            quads.push(Quad::fill(view.to_pixels(side), color, 0.0));
        }
    }
}
