# Oxide

An independent web browser written in Rust, with its own engine. Early
development: it cannot display web pages yet and is not safe for real browsing.

## Build

```sh
./scripts/setup.sh
cargo run -p oxide-desktop            # open the browser window
cargo test --workspace
cargo run -p oxide-desktop -- --screenshot shot.png --theme dark
```

## What works

A native window with tabs, per-tab history, an address bar, light and dark
themes and a settings panel. The page area is a placeholder: the engine is not
connected yet, and nothing is fetched.

| Shortcut (Cmd on macOS, Ctrl elsewhere) | Action |
|---|---|
| Cmd+T / Cmd+W | New tab / close tab |
| Cmd+L | Focus the address bar |
| Cmd+[ / Cmd+] | Back / forward |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab |
| Cmd+1 to Cmd+8 | Select tab |
| Cmd+, | Settings |

Settings and history are lost when the window closes.

## Documentation

[Architecture](ARCHITECTURE.md) · [Roadmap](ROADMAP.md) ·
[Compatibility](COMPATIBILITY.md) · [Security](SECURITY.md) ·
[Performance](PERFORMANCE.md) · [Contributing](CONTRIBUTING.md)

No license has been chosen yet, so all rights are reserved for now.
