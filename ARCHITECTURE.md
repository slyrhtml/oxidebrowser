# Architecture

## Data flow

```text
URL -> fetch -> decode -> HTML tokenizer -> tree builder -> Document
    -> style (cascade) -> layout -> display list -> GPU -> window
```

## Crates

| Crate | Responsibility | State |
|---|---|---|
| `oxide-dom` | Arena-backed document tree | implemented |
| `oxide-html` | Encoding detection, tokenizer, tree builder | partial |
| `oxide-css` | CSS tokenizer, rules, selectors, media queries | partial |
| `oxide-style` | Selector matching, cascade, computed values | partial |
| `oxide-layout` | Block and inline layout | partial |
| `oxide-paint` | Display list | partial |
| `oxide-svg` | SVG reader and rasterizer | partial |
| `oxide-script` | JavaScript parser and interpreter ([ADR 0005](docs/architecture/0005-oxide-script.md)); the engine gives it a DOM ([ADR 0006](docs/architecture/0006-dom-for-scripts.md), [ADR 0007](docs/architecture/0007-waiting-functions.md), [ADR 0008](docs/architecture/0008-modules.md)) | partial |
| `oxide-network` | Loading and access policy | partial |
| `oxide-engine` | Ties the pipeline together ([ENGINE.md](ENGINE.md)) | partial |
| `oxide-gpu` | Fonts and wgpu drawing | partial |
| `apps/oxide-desktop` | Window, interface, tabs, loader and layout threads | partial |

`oxide-layout` sees fonts only through a `TextMeasurer` trait, so the engine is
testable without a GPU.

## Threads

- The window thread runs the interface and drawing.
- One layout thread runs style, layout and painting into a display list. It
  works on a snapshot of the page, so the window thread can keep changing the
  page. Only the newest request of each tab is done.
- Four loader threads fetch, parse and decode images. Which background images a
  page shows is known only after layout, so the layout reports them and they are
  fetched then.

The window draws the last layout that arrived, which may be a step behind. Both
the layout and window threads hold the system's fonts, one to measure and one
to draw.

## Planned process model

Browser, content, GPU, network, AI agent and utility processes, connected by
typed, bounded IPC. Today everything runs in one process
([ADR 0002](docs/architecture/0002-single-process-first.md)).

## Rules for module boundaries

- No circular crate dependencies and no global mutable state.
- Engine crates never depend on the application or UI crates.
- AI and automation code (not yet written) reach pages only through a
  permission-checked API, never through engine internals.
- `unsafe` is forbidden workspace-wide; relaxing that needs an ADR.
