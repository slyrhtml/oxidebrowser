# Dependency policy

## Never allowed

No browser engine, webview or foreign script engine, in any role: not shipped,
not as a fallback, not as a test shortcut. That covers Chromium, Blink, CEF,
Electron, WebView2, WebKit, WebKitGTK, WKWebView, Gecko, Servo and their engine
components (html5ever, cssparser, selectors, stylo, webrender), and V8,
JavaScriptCore, SpiderMonkey and other third-party JavaScript engines.

Third-party layout engines (for example taffy) are also excluded: HTML to pixels
is Oxide's own code.

`tests/policy` fails the build if a listed crate appears in `Cargo.lock`. The
list is a safety net, not the policy: review every new dependency against the
text above.

## Allowed

General-purpose libraries: windowing, GPU access, font discovery, shaping and
rasterisation, TLS and cryptography, HTTP, URL and character-encoding handling,
image codecs, databases and OS integration.

## Adding a dependency

State in the commit why it is needed, check its license (MIT, Apache-2.0, BSD,
Zlib or similar), maintenance activity and known advisories, and keep default
features off where that helps. Record material choices in `docs/architecture/`.
