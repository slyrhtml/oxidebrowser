//! Fails if a browser engine, webview or foreign script engine appears anywhere
//! in the resolved dependency tree. See docs/development/dependencies.md.

/// Exact crate names that must never be resolved.
const BANNED: &[&str] = &[
    // Webviews and browser shells
    "wry",
    "tauri",
    "webview",
    "webview2",
    "webview2-com",
    "webkit2gtk",
    "webkit6",
    "objc2-web-kit",
    "cef",
    "chromiumoxide",
    "headless_chrome",
    "fantoccini",
    "thirtyfour",
    // Script engines
    "v8",
    "rusty_v8",
    "deno_core",
    "mozjs",
    "mozjs_sys",
    "rquickjs",
    "quick-js",
    "boa_engine",
    // Engine components from other browsers
    "servo",
    "libservo",
    "html5ever",
    "markup5ever",
    "cssparser",
    "selectors",
    "stylo",
    "webrender",
    "blitz",
    "blitz-dom",
    "taffy",
];

#[test]
fn no_banned_crates_in_the_lockfile() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock");
    let lock = std::fs::read_to_string(path).expect("Cargo.lock is committed");
    let names: Vec<&str> = lock
        .lines()
        .filter_map(|line| line.strip_prefix("name = \"")?.strip_suffix('"'))
        .collect();
    assert!(
        !names.is_empty(),
        "could not read package names from {path}"
    );
    let found: Vec<_> = names.iter().filter(|n| BANNED.contains(n)).collect();
    assert!(found.is_empty(), "banned crates in Cargo.lock: {found:?}");
}
