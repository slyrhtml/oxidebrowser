//! Fonts, measurement and glyph drawing.

use std::collections::HashMap;

use glyphon::{
    Attrs, Buffer, Cache, Color as GlyphColor, ColorMode, Family, FontSystem, Metrics,
    PrepareError, Resolution, Shaping, Style, SwashCache, TextArea, TextAtlas, TextBounds,
    TextRenderer, Viewport, Weight, Wrap,
};
use oxide_layout::{Font, TextMeasurer};
use oxide_style::{Color, FontFamily};

use crate::{Batch, PageView};

/// Entries kept before a cache is emptied.
const MAX_CACHED: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct FontKey {
    size: u32,
    weight: u16,
    italic: bool,
    family: FontFamily,
}

impl From<Font> for FontKey {
    fn from(font: Font) -> Self {
        Self {
            size: font.size.to_bits(),
            weight: font.weight,
            italic: font.italic,
            family: font.family,
        }
    }
}

/// The installed fonts. Layout measures with it and the renderer shapes with
/// it, so both agree. Creating one scans the system's fonts.
pub struct TextEngine {
    system: FontSystem,
    widths: HashMap<FontKey, HashMap<String, f32>>,
    cached: usize,
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TextEngine {
    pub fn new() -> Self {
        let mut system = FontSystem::new();
        let database = system.db_mut();
        let installed: std::collections::HashSet<String> = database
            .faces()
            .flat_map(|face| face.families.iter().map(|f| f.0.clone()))
            .collect();
        let first = |candidates: &[&str]| {
            candidates
                .iter()
                .find(|c| installed.contains(**c))
                .map(|c| (*c).to_owned())
        };
        if let Some(name) = first(&[
            "Times New Roman",
            "Times",
            "Liberation Serif",
            "DejaVu Serif",
        ]) {
            database.set_serif_family(name);
        }
        if let Some(name) = first(&[
            "Helvetica Neue",
            "Helvetica",
            "Arial",
            "Segoe UI",
            "Liberation Sans",
            "DejaVu Sans",
        ]) {
            database.set_sans_serif_family(name);
        }
        if let Some(name) = first(&[
            "Menlo",
            "Consolas",
            "Liberation Mono",
            "DejaVu Sans Mono",
            "Courier New",
        ]) {
            database.set_monospace_family(name);
        }
        Self {
            system,
            widths: HashMap::new(),
            cached: 0,
        }
    }

    fn shape(&mut self, text: &str, font: Font) -> Buffer {
        let size = font.size.max(0.1);
        let mut buffer = Buffer::new(&mut self.system, Metrics::new(size, size * 1.2));
        let attrs = Attrs::new()
            .family(match font.family {
                FontFamily::Serif => Family::Serif,
                FontFamily::SansSerif => Family::SansSerif,
                FontFamily::Monospace => Family::Monospace,
            })
            .weight(Weight(font.weight))
            .style(if font.italic {
                Style::Italic
            } else {
                Style::Normal
            });
        buffer.set_wrap(&mut self.system, Wrap::None);
        buffer.set_size(&mut self.system, None, None);
        buffer.set_text(&mut self.system, text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.system, false);
        buffer
    }
}

impl TextMeasurer for TextEngine {
    fn width(&mut self, text: &str, font: Font) -> f32 {
        let key = FontKey::from(font);
        if let Some(&width) = self.widths.get(&key).and_then(|w| w.get(text)) {
            return width;
        }
        let width = self
            .shape(text, font)
            .layout_runs()
            .map(|run| run.line_w)
            .fold(0.0, f32::max);
        if self.cached >= MAX_CACHED {
            self.widths.clear();
            self.cached = 0;
        }
        self.cached += 1;
        self.widths
            .entry(key)
            .or_default()
            .insert(text.to_owned(), width);
        width
    }
}

pub(crate) struct Run<'a> {
    pub x: f32,
    pub baseline: f32,
    pub text: &'a str,
    pub font: Font,
    pub color: Color,
}

pub(crate) struct TextPainter {
    swash: SwashCache,
    viewport: Viewport,
    atlas: TextAtlas,
    /// One per batch, kept for reuse.
    renderers: Vec<TextRenderer>,
    shaped: HashMap<(FontKey, String), Buffer>,
}

impl TextPainter {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Self {
        let cache = Cache::new(device);
        let viewport = Viewport::new(device, &cache);
        let atlas = TextAtlas::with_color_mode(device, queue, &cache, format, ColorMode::Web);
        Self {
            swash: SwashCache::new(),
            viewport,
            atlas,
            renderers: Vec::new(),
            shaped: HashMap::new(),
        }
    }

    /// Prepares the text of each batch. `batches[i]` clips `runs[i]`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        fonts: &mut TextEngine,
        runs: &[Vec<Run<'_>>],
        view: PageView,
        batches: &[Batch],
        target: [u32; 2],
    ) -> Result<(), String> {
        self.viewport.update(
            queue,
            Resolution {
                width: target[0],
                height: target[1],
            },
        );
        if self.shaped.len() > MAX_CACHED {
            self.shaped.clear();
        }
        while self.renderers.len() < batches.len() {
            let renderer = TextRenderer::new(&mut self.atlas, device, Default::default(), None);
            self.renderers.push(renderer);
        }
        for ((batch, runs), renderer) in batches.iter().zip(runs).zip(&mut self.renderers) {
            let keys: Vec<(FontKey, String)> = runs
                .iter()
                .map(|run| (FontKey::from(run.font), run.text.to_owned()))
                .collect();
            for (key, run) in keys.iter().zip(runs) {
                if !self.shaped.contains_key(key) {
                    let buffer = fonts.shape(run.text, run.font);
                    self.shaped.insert(key.clone(), buffer);
                }
            }
            let int = |v: u32| i32::try_from(v).unwrap_or(i32::MAX);
            let [x, y, width, height] = batch.scissor;
            let bounds = TextBounds {
                left: int(x),
                top: int(y),
                right: int(x + width),
                bottom: int(y + height),
            };
            let areas = keys.iter().zip(runs).filter_map(|(key, run)| {
                let buffer = self.shaped.get(key)?;
                // Place the buffer so its own baseline lands on the layout's.
                let line_y = buffer.layout_runs().next()?.line_y;
                Some(TextArea {
                    buffer,
                    left: view.origin[0] + (run.x - view.scroll[0]) * view.scale,
                    top: view.origin[1] + (run.baseline - line_y - view.scroll[1]) * view.scale,
                    scale: view.scale,
                    bounds,
                    default_color: GlyphColor::rgba(
                        run.color.r,
                        run.color.g,
                        run.color.b,
                        run.color.a,
                    ),
                    custom_glyphs: &[],
                })
            });
            renderer
                .prepare(
                    device,
                    queue,
                    &mut fonts.system,
                    &mut self.atlas,
                    &self.viewport,
                    areas,
                    &mut self.swash,
                )
                .map_err(|error| match error {
                    PrepareError::AtlasFull => "too much text to fit in the glyph atlas".to_owned(),
                })?;
        }
        Ok(())
    }

    pub(crate) fn render(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        batch: usize,
    ) -> Result<(), String> {
        let Some(renderer) = self.renderers.get(batch) else {
            return Ok(());
        };
        renderer
            .render(&self.atlas, &self.viewport, pass)
            .map_err(|e| e.to_string())
    }

    pub(crate) fn trim(&mut self) {
        self.atlas.trim();
    }
}
