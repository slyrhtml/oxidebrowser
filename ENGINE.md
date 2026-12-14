# Oxide Engine

The engine has no dependency on windows, GPUs or the application.

```rust
let engine = oxide_engine::Engine::new();
// Blocking: run on a worker thread.
let mut page = engine.load(&Request { url, from: None, form: None })?;
// CPU work: repeat when the viewport changes. `fonts` implements TextMeasurer.
let rendered = page.render(&media, &mut fonts);
// rendered.display (draw list), rendered.target_at(..), rendered.anchors
// Forms: page.click(..), page.type_text(..), page.key(..) return an Effect,
// such as Redraw (render again) or Submit (load what it names).
```

`page.snapshot()` gives a copy that can be rendered on another thread.

This is an early interface and will change. Styles are computed again only when
the viewport or media settings change, or a query container changes size, not
otherwise after form input or when images arrive. Layout and painting are not
incremental: every change redoes the whole document.

## Pipeline

1. **Fetch** (`oxide-network`): schemes, redirects, size limit, access policy.
2. **Decode and parse** (`oxide-html`): encoding sniffing, tokens, tree.
3. **Stylesheets** (`oxide-css`): user agent, `<style>`, `<link>`, `style=""`.
4. **Style** (`oxide-style`): matching and cascade, one computed style per
   element.
5. **Layout** (`oxide-layout`): box tree, block and inline formatting. On pages
   with `@container` rules, steps 4 and 5 repeat until container sizes stop
   changing, at most four times.
6. **Paint** (`oxide-paint`): a flat display list in painting order. SVG
   pictures (`oxide-svg`) become pixels here, at the size they are shown.
7. **Draw** (`oxide-gpu`): instanced quads and a glyph atlas, clipped to the
   page area, under the browser interface.

## Choices worth knowing

- What the user types and ticks is kept apart from the document, which holds
  only the markup's defaults.
- Text is measured and shaped by the same code, so layout and drawing agree.
  Baselines assume an ascent of 0.8 em rather than reading font metrics.
- The display list is in CSS painting order. The GPU draws it in batches, each
  its boxes then its text, and starts a new batch when the clip changes or a box
  must cover earlier text.
- A tiled background is one rectangle whose texture repeats, however small the
  tile. A gradient is a strip of colors made when painting, which the image
  shader lays across the tile.
- An `<svg>` element is one box to layout, like an image. After styling, its
  shapes are gathered into a picture, which is kept with the styles.
- A vector picture is drawn on the CPU at twice its size on the page, and the
  last few sizes are kept.
- Painting is what finds out which background images are wanted:
  `Rendered::backgrounds_wanted` lists those that have not arrived.
- Scroll positions are not part of layout. The display list records clip, scroll
  and fixed regions, and positions are applied when drawing and hit testing.
- An inline element containing a block is treated as a block.
- Transforms are applied to the finished box tree, moving each transformed box
  and what it holds. They change nothing about where other boxes go.
- `::before` and `::after` boxes are styled along with their element and built
  with its children. They have no node in the document; layout and paint record
  which element made them, for document order and clicks.
- Trial layouts, used to find heights in flex containers and tables, leave no
  trace and are cached.

## Script

A page asked to run its scripts gets one `oxide-script` realm for as long as it
lives ([ADR 0006](docs/architecture/0006-dom-for-scripts.md)). Scripts run on
the loading thread before the first layout, and handlers and timers later on the
window's thread. While one runs, it holds the document and the forms. If the
document changed, computed styles are dropped, `<style>` elements are read
again and the page is laid out anew.

Nodes that a script listens to are marked, and marked ones are hit targets
alongside links and controls, so pages without listeners pay nothing extra. A
click is told to scripts first; unless one calls `preventDefault`, the link or
control around the node acts as usual.
