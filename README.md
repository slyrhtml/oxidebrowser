# Oxide

An independent web browser written in Rust, with its own engine. Early
development: it renders simple pages, breaks complex ones, and is **not safe
for sensitive browsing**.

## Build and run

```sh
./scripts/setup.sh                                        # once: git hooks
cargo run --release -p oxide-desktop                      # open the browser
cargo run --release -p oxide-desktop -- tests/fixtures/index.html example.com
cargo run --release -p oxide-desktop -- --screenshot shot.png example.com
cargo run --release -p oxide-desktop -- --javascript tests/fixtures/script.html
cargo run --release -p oxide-desktop -- --script hello.js    # run a script file
cargo test --workspace
```

## What works

- Native window with tabs, history, address bar, light and dark interface, page
  zoom and a settings panel
- Loading over HTTP, HTTPS, `file:` and `data:`, on background threads
- Oxide's own HTML parser, CSS cascade, block and inline layout and GPU painting
- PNG, JPEG, GIF and WebP images, background images, and linear and radial
  gradients
- SVG pictures and icons: shapes and gradients, not text, drawn by Oxide's own
  code
- Text and boxes added with `::before` and `::after`
- Flexbox, grid, tables, floats, `inline-block`, relative, absolute and fixed positioning, `z-index`
  and scrolling boxes
- Forms: text fields, checkboxes, radio buttons, selects and buttons, sent by
  GET or POST
- Links, fragment links, scrolling by wheel, keyboard and scrollbar
- Experimental and off by default: page scripts, run by Oxide's own
  interpreter, with a small DOM, events and timers

## What does not

JavaScript covers too little of the language and the web's APIs for most sites,
so it is off unless asked for. There are no cookies (so signing
in does not work), persistence, find in page, or process isolation. Pages that
depend on these look wrong or do not work. Some sites refuse unfamiliar browsers. See [COMPATIBILITY.md](COMPATIBILITY.md).

Whatever is typed in the address bar that is not an address or a file path is
searched for with DuckDuckGo, so those words are sent to DuckDuckGo. Opening a
result relies on a redirect that needs JavaScript left off, as it is by default:
Oxide's scripts cannot go to another address.

| Shortcut (Cmd on macOS, Ctrl elsewhere) | Action |
|---|---|
| Cmd+T / Cmd+W | New tab / close tab |
| Cmd+L / Cmd+R | Address bar / reload |
| Cmd+[ / Cmd+] | Back / forward |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab |
| Cmd+1 to Cmd+8 | Select tab |
| Cmd + / − / 0 | Page zoom |
| Cmd+click, middle click | Open link in a new tab |
| Arrows, Space, Page Up/Down, Home, End | Scroll, outside form fields |
| Tab / Shift+Tab, Escape | Next / previous form control, leave it |
| Cmd+, | Settings |

## Documentation

[Architecture](ARCHITECTURE.md) · [Engine](ENGINE.md) · [Roadmap](ROADMAP.md) ·
[Compatibility](COMPATIBILITY.md) · [Security](SECURITY.md) ·
[Performance](PERFORMANCE.md) · [Contributing](CONTRIBUTING.md)

No license has been chosen yet, so all rights are reserved for now.
