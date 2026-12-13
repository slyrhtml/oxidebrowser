//! Draws Oxide display lists with wgpu.
//!
//! Boxes are instanced quads with rounded corners; text is shaped by
//! cosmic-text and drawn from a glyph atlas. The list is drawn in batches, each
//! its boxes, then its images, then its text. A new batch starts when the clip
//! changes, or when something has to cover text or an image already in it.

mod borders;
mod images;
mod quads;
mod text;

use std::ops::Range;

use oxide_layout::Rect;
use oxide_paint::{
    Bitmap, DisplayItem, DisplayList, FrameKind, Placement, Ramp, ScrollOffsets, intersect,
};
use oxide_style::Color;

use images::{ImagePainter, Instance};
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

pub struct PageRenderer {
    quads: Quads,
    text: TextPainter,
    images: ImagePainter,
    batches: Vec<Batch>,
}

/// Drawing that shares a clip and can be done boxes first.
struct Batch {
    /// In whole physical pixels.
    scissor: [u32; 4],
    quads: Range<u32>,
    images: Range<u32>,
}

/// Builds the batches from a display list.
struct Batcher<'a> {
    view: PageView,
    target: [u32; 2],
    /// The page area, in document coordinates.
    visible: Rect,
    quads: Vec<Quad>,
    /// The text of each finished or current batch.
    runs: Vec<Vec<text::Run<'a>>>,
    batches: Vec<Batch>,
    images: Vec<(Instance, &'a Bitmap)>,
    /// Areas covered by the current batch's text and images.
    covered: Vec<Rect>,
}

impl<'a> Batcher<'a> {
    fn scissor(&self, clip: Rect) -> [u32; 4] {
        let [x, y, width, height] = self.view.to_pixels(clip);
        let clamp = |v: f32, max: u32| (v.max(0.0).round() as u32).min(max);
        let left = clamp(x, self.target[0]);
        let top = clamp(y, self.target[1]);
        let right = clamp(x + width, self.target[0]);
        let bottom = clamp(y + height, self.target[1]);
        [left, top, right - left, bottom - top]
    }

    /// The batch to add to, given the clip and the box about to be drawn.
    fn batch(&mut self, clip: Rect, covering: Option<Rect>) {
        let scissor = self.scissor(clip);
        let hides_text = covering.is_some_and(|area| {
            self.covered
                .iter()
                .any(|&text| intersect(area, text).is_some())
        });
        if hides_text || self.batches.last().is_none_or(|b| b.scissor != scissor) {
            let at = self.quads.len() as u32;
            let image = self.images.len() as u32;
            self.batches.push(Batch {
                scissor,
                quads: at..at,
                images: image..image,
            });
            self.runs.push(Vec::new());
            self.covered.clear();
        }
    }

    /// Adds a box given in document coordinates, already moved into place.
    fn quad(&mut self, clip: Rect, area: Rect, make: impl FnOnce([f32; 4], f32) -> Quad) {
        self.many(clip, area, |pixels, scale| [make(pixels, scale)]);
    }

    /// Several quads that together stay within `area`.
    fn many<Made: IntoIterator<Item = Quad>>(
        &mut self,
        clip: Rect,
        area: Rect,
        make: impl FnOnce([f32; 4], f32) -> Made,
    ) {
        if intersect(area, clip).is_none() {
            return;
        }
        self.batch(clip, Some(area));
        self.quads
            .extend(make(self.view.to_pixels(area), self.view.scale));
        if let Some(batch) = self.batches.last_mut() {
            batch.quads.end = self.quads.len() as u32;
        }
    }

    /// Everything about an image but where it is drawn.
    fn instance(
        &self,
        tile: Rect,
        repeat: [bool; 2],
        ramp: Option<Ramp>,
        round: Option<(Rect, f32)>,
    ) -> Instance {
        let flag = |on: bool| f32::from(u8::from(on));
        let scale = self.view.scale;
        let mut instance = Instance {
            tile: self.view.to_pixels(tile),
            repeat: repeat.map(flag),
            ..bytemuck::Zeroable::zeroed()
        };
        if let Some(ramp) = ramp {
            let [x, y] = ramp.origin;
            let [across, down] = ramp.per_pixel;
            instance.line = [x * scale, y * scale, across / scale, down / scale];
            let shape = if ramp.radial { 2.0 } else { 1.0 };
            instance.along = [ramp.start, ramp.scale, shape, flag(ramp.repeating)];
        }
        if let Some((rect, radius)) = round {
            instance.round = self.view.to_pixels(rect);
            instance.radius = radius * scale;
        }
        instance
    }

    fn image(&mut self, clip: Rect, area: Rect, mut instance: Instance, bitmap: &'a Bitmap) {
        if intersect(area, clip).is_none() {
            return;
        }
        // Images draw after boxes, so one that covers text starts afresh.
        self.batch(clip, Some(area));
        instance.rect = self.view.to_pixels(area);
        self.images.push((instance, bitmap));
        self.covered.push(area);
        if let Some(batch) = self.batches.last_mut() {
            batch.images.end = self.images.len() as u32;
        }
    }

    fn text(&mut self, clip: Rect, bounds: Rect, run: text::Run<'a>) {
        if intersect(bounds, clip).is_none() {
            return;
        }
        self.batch(clip, None);
        // Tighter than the culling bounds, so neighbors do not count.
        let size = run.font.size;
        self.covered.push(Rect {
            x: run.x,
            y: run.baseline - size * 0.85,
            width: bounds.width - size * 2.0,
            height: size * 1.1,
        });
        if let Some(runs) = self.runs.last_mut() {
            runs.push(run);
        }
    }

    fn add(&mut self, list: &'a DisplayList, offsets: &ScrollOffsets) {
        let viewport = [self.visible.width, self.visible.height];
        let placements = list.placements(self.view.scroll, viewport, offsets);
        let page = Placement {
            offset: [0.0, 0.0],
            clip: None,
        };
        let visible = self.visible;
        let clip_of = |p: Placement| match p.clip {
            Some(clip) => intersect(clip, visible),
            None => Some(visible),
        };
        let mut placement = page;
        for item in &list.items {
            if let DisplayItem::Frame(frame) = item {
                placement = frame.map_or(page, |f| placements[f]);
                continue;
            }
            let Some(clip) = clip_of(placement) else {
                continue;
            };
            match item {
                DisplayItem::Rect {
                    rect,
                    color,
                    radius,
                } => self.quad(clip, placement.apply(*rect), |pixels, scale| {
                    Quad::fill(pixels, *color, radius * scale)
                }),
                DisplayItem::Border {
                    rect,
                    widths,
                    colors,
                    radius,
                } => border(
                    self,
                    clip,
                    placement.apply(*rect),
                    *widths,
                    *colors,
                    *radius,
                ),
                DisplayItem::Image {
                    rect,
                    tile,
                    repeat,
                    bitmap,
                    ramp,
                    round,
                } => {
                    let (area, tile) = (placement.apply(*rect), placement.apply(*tile));
                    let round = round.map(|(rect, radius)| (placement.apply(rect), radius));
                    let instance = self.instance(tile, *repeat, *ramp, round);
                    self.image(clip, area, instance, bitmap);
                }
                DisplayItem::Text {
                    x,
                    baseline,
                    width,
                    text,
                    font,
                    color,
                } => {
                    let x = x + placement.offset[0];
                    let baseline = baseline + placement.offset[1];
                    // Generous bounds, so glyphs that overhang are kept.
                    let bounds = Rect {
                        x: x - font.size,
                        y: baseline - font.size * 1.5,
                        width: width + font.size * 2.0,
                        height: font.size * 2.5,
                    };
                    let run = text::Run {
                        x,
                        baseline,
                        text,
                        font: *font,
                        color: *color,
                    };
                    self.text(clip, bounds, run);
                }
                DisplayItem::ScrollIndicator(frame) => {
                    let FrameKind::Scroll { node, max } = list.frames[*frame].kind else {
                        continue;
                    };
                    // The indicator stays at the edge of the box, so it is not
                    // moved by the scrolling it shows.
                    let area = placement.apply(list.frames[*frame].rect);
                    let at = offsets.get(&node).copied().unwrap_or_default();
                    for thumb in thumbs(area, at, max).into_iter().flatten() {
                        self.quad(clip, thumb, |pixels, scale| {
                            let gray = Color {
                                r: 0,
                                g: 0,
                                b: 0,
                                a: 90,
                            };
                            Quad::fill(pixels, gray, 2.0 * scale)
                        });
                    }
                }
                DisplayItem::Frame(_) => {}
            }
        }
    }
}

/// The scroll thumbs of a box, along its right and bottom edges.
fn thumbs(area: Rect, at: [f32; 2], max: [f32; 2]) -> [Option<Rect>; 2] {
    let thumb = |length: f32, max: f32, at: f32| {
        let size = (length * length / (length + max)).max(16.0).min(length);
        let start = (length - size) * (at.clamp(0.0, max) / max);
        (start, size)
    };
    let vertical = (max[1] > 0.0).then(|| {
        let (start, size) = thumb(area.height, max[1], at[1]);
        Rect {
            x: area.right() - 6.0,
            y: area.y + start,
            width: 4.0,
            height: size,
        }
    });
    let horizontal = (max[0] > 0.0).then(|| {
        let (start, size) = thumb(area.width, max[0], at[0]);
        Rect {
            x: area.x + start,
            y: area.bottom() - 6.0,
            width: size,
            height: 4.0,
        }
    });
    [vertical, horizontal]
}

impl PageRenderer {
    /// `format` must not be an sRGB format: colors are written as authored.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        Self {
            quads: Quads::new(device, format),
            text: TextPainter::new(device, queue, format),
            images: ImagePainter::new(device, format),
            batches: Vec::new(),
        }
    }

    /// Uploads what is visible of `list`. Call before [`render`](Self::render).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        fonts: &mut TextEngine,
        list: &DisplayList,
        offsets: &ScrollOffsets,
        view: PageView,
        target: [u32; 2],
    ) -> Result<(), String> {
        self.batches.clear();
        let visible = view.visible();
        let mut batcher = Batcher {
            view,
            target,
            visible,
            quads: Vec::new(),
            runs: Vec::new(),
            batches: Vec::new(),
            images: Vec::new(),
            covered: Vec::new(),
        };
        let [_, _, width, height] = batcher.scissor(visible);
        if width == 0 || height == 0 {
            return Ok(());
        }
        batcher.quad(visible, visible, |pixels, _| {
            Quad::fill(pixels, list.canvas, 0.0)
        });
        batcher.add(list, offsets);
        self.images.prepare(device, queue, &batcher.images, target);

        self.quads.prepare(device, queue, &batcher.quads, target);
        self.text.prepare(
            device,
            queue,
            fonts,
            &batcher.runs,
            view,
            &batcher.batches,
            target,
        )?;
        self.batches = batcher.batches;
        Ok(())
    }

    pub fn render(&self, pass: &mut wgpu::RenderPass<'_>) -> Result<(), String> {
        for (index, batch) in self.batches.iter().enumerate() {
            let [x, y, width, height] = batch.scissor;
            if width == 0 || height == 0 {
                continue;
            }
            pass.set_scissor_rect(x, y, width, height);
            self.quads.render(pass, batch.quads.clone());
            self.images.render(pass, batch.images.clone());
            self.text.render(pass, index)?;
        }
        Ok(())
    }

    /// Frees glyphs that the last frame did not use.
    pub fn trim(&mut self) {
        self.text.trim();
        self.images.trim();
    }
}

fn border(
    batcher: &mut Batcher<'_>,
    clip: Rect,
    rect: Rect,
    widths: oxide_style::Edges<f32>,
    colors: oxide_style::Edges<Color>,
    radius: f32,
) {
    // A rounded border is one ring, so it takes a single width and color.
    if radius > 0.0 {
        let width = widths.top.max(widths.left);
        batcher.quad(clip, rect, |pixels, scale| {
            Quad::ring(pixels, colors.top, radius * scale, width * scale)
        });
        return;
    }
    if borders::needs_mitres(widths, colors) {
        batcher.many(clip, rect, |pixels, scale| {
            let scaled = oxide_style::Edges {
                top: widths.top * scale,
                right: widths.right * scale,
                bottom: widths.bottom * scale,
                left: widths.left * scale,
            };
            borders::strips(pixels, scaled, colors)
                .into_iter()
                .map(|(strip, color)| Quad::fill(strip, color, 0.0))
        });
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
            batcher.quad(clip, side, |pixels, _| Quad::fill(pixels, color, 0.0));
        }
    }
}
