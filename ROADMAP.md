# Roadmap

| Phase | Scope | State |
|---|---|---|
| 0 | Workspace, policy, docs, CI, document tree | done |
| 1 | Native application shell | done (tested on macOS only) |
| 2 | First independent page renderer | done (run on macOS only) |
| 3 | Wider HTML and CSS | in progress |
| 4 | Oxide Script and dynamic documents | in progress |
| 5 | Security and persistence | planned |
| 6 | Browser features | planned |
| 7 | Optional AI | planned |
| 8 | Automation | planned |
| 9 | Advanced AI assistance | planned |
| 10 | Hardening and release | planned |

## Phase 3

Done: `overflow`, positioning, floats, `inline-block`, flexbox, tables, raster
images, forms, layout on its own thread with styles reused when they cannot have
changed, random-input tests of the parsers and layout, `calc()`, `min()`,
`max()` and `clamp()`, grid, background images, linear and radial gradients,
`::before` and `::after`, `text-indent`, transforms that move or hide boxes, SVG
shapes and gradients, `@supports`, cascade layers, range media queries, logical
properties, whole selectors in `:is()`, `:where()` and `:not()`,
`display: contents`, CSS nesting, `:has()` and size container queries.

Not done: transforms that turn or resize, SVG text, clipping and masks,
incremental layout and coverage-guided fuzzing.

## Phase 4

Done: a lexer, parser and tree-walking interpreter for a subset of JavaScript,
including classes, destructuring, `async` functions and modules, with the everyday
built-in objects, `JSON`, promises and limits on time, memory and recursion, run
by `oxide --script`; and, when turned on, page scripts with a small DOM, events,
timers and redrawing ([COMPATIBILITY.md](COMPATIBILITY.md#javascript)). Test
pages change their content through JavaScript, and a failing script does not
take the browser down.

Not done: regular expression matching, garbage collection, Test262, generators,
import maps, `await` outside functions, loading data from scripts, navigation from scripts, and
trying real sites.

