# ADR 0006: The DOM scripts see

Status: accepted.

[Oxide Script](0005-oxide-script.md) knows nothing of pages. To give scripts a
document without teaching it about one:

- The interpreter lets its embedder attach a `Host` and a prelude, a script that
  runs first and is handed two functions no other script can reach: one that
  calls the host, and one that makes a function from the text of an attribute
  such as `onclick`. Only plain values cross between them.
- The engine writes nodes, events, timers and the `window` object in JavaScript
  (`script/dom.js`), over a short list of operations on the document
  (`script/host.rs`). A node is a number to the host, and every number and name
  a script passes is checked there.
- The host owns the page's document and forms only while a script runs. They
  are moved in before and back after, so there is one copy and no shared
  mutable state.
- A change to the document throws away computed styles and lays the whole page
  out again.

Writing the DOM in JavaScript keeps the unsafe-to-get-wrong part, which is the
Rust, small, and needs no binding generator. The price is speed: every property
read goes through the interpreter, and the prelude runs again for every page.
Both are to be measured before being changed.

The `onclick` attribute, listeners and timers make no difference to a page that
runs no scripts, which is still the default.
