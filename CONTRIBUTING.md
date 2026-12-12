# Contributing

Read [AGENTS.md](AGENTS.md) first: it holds the commit and branch rules.

```sh
./scripts/setup.sh                                   # once, enables the hook
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Requires a current stable Rust (1.92 or newer). On Linux, GPU and window support
need the usual Vulkan or GL drivers and X11 or Wayland libraries.
