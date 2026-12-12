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
| `apps/oxide-desktop` | Window, event loop, GPU surface, browser interface | implemented (shell only) |

Further crates are added only when there is working code for them.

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
