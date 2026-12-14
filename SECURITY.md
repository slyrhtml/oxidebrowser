# Security

**Oxide is not safe for everyday or sensitive browsing.** It has no sandbox, no
process isolation and no security review.

## Threat model

Treat as hostile: every page, subresource, redirect, downloaded file and, later,
every extension and every instruction produced by an AI model. Web content must
never reach privileged browser capabilities.

## Required before sensitive browsing

- Origin model, same-origin policy, CORS, CSP and mixed-content blocking
- Cookie handling with partitioning
- Process isolation and per-platform sandboxing
- Secure credential storage and signed updates
- Independent security testing and coverage-guided fuzzing of parsers

## In place today

- `unsafe` is forbidden in Oxide's own crates. Dependencies do contain `unsafe`.
- A test blocks known engine and webview crates.
- TLS through `rustls`, with certificates checked by the operating system.
- Web pages cannot open or load local files; HTTPS pages cannot load HTTP
  stylesheets or images, or send a form over HTTP.
- A posted form is sent once: never again on reload or history movement, and
  not to the target of a redirect that asks for it to be resent.
- Passwords are masked on screen. They stay in ordinary memory, and nothing is
  saved.
- Limits on resource size, nesting depth, attributes, selector length, `var()`
  expansion, queued loads, and image count, dimensions and memory.
- Address-bar input that is not an address or a file path is sent over HTTPS to
  DuckDuckGo as a search. Nothing is sent while typing, only on Enter. This
  includes a mistyped address with no dot in it, and anything pasted there by
  mistake. There is no setting to turn it off yet.
- Pages run no scripts unless the user turns them on.
- With scripts on (`--javascript` or the setting), a page's code runs in the
  interpreter, inside the browser process, with no sandbox. It is given its own
  document and forms, and no direct way to reach files. It can cause requests
  with `import` and `import()` while the page loads, and by writing styles that
  name background images, both under the same rules as the page's own markup: a
  web page cannot name a local file, nor a secure page an insecure address.
  Unlike other browsers Oxide checks no CORS headers, so a page can read what a
  module from another server exports, including one on the local network. Time, memory,
  recursion, nodes and tree depth are limited, and a panic in the interpreter is
  caught. Regular expressions from a page are matched by a backtracking engine
  whose work counts against the script and whose memory is capped, so a pattern
  that backtracks without end is stopped. Content Security Policy is **not** honoured, so injected script that a
  policy would block does run. Do not turn scripts on for a page you would not
  trust.
- `oxide --script` runs a file you name. A script can compute, write to the
  console and import other `.js` and `.mjs` files from the disk. It is given no
  other access to files and none to the network. Its steps, memory, recursion,
  string and array sizes are limited. The limits are not a sandbox
  for hostile code: the interpreter runs inside the browser process.
- SVG is read by Oxide's HTML parser, not an XML one, so document type entities
  are never expanded and no other files are read. The shapes, `<use>` repeats,
  nesting, pixels and drawing work of a picture are all limited.
- A background image is fetched only when a layout shows a box that uses it,
  under the same rules as other images.
- Images are decoded by pure-Rust decoders, inside the browser process. A panic
  in one costs only that image.
- A panic while loading or laying out a page is caught and reported. A panic
  during drawing still ends the browser.

`cargo test` throws damaged and random pages, stylesheets, bytes and images at
the engine (`tests/fuzz`). This is random mutation, not coverage-guided fuzzing,
so passing it says little about what a determined attacker could find. To run
longer:

```sh
OXIDE_FUZZ_ITERATIONS=5000 cargo test --release -p oxide-fuzz
```

## Reporting a vulnerability

Use GitHub's private vulnerability reporting on this repository. Do not put
exploit details in a public issue.
