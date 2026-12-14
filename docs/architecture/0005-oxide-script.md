# ADR 0005: Oxide Script

Status: accepted.

Oxide runs no one else's JavaScript engine ([ADR 0001](0001-independent-engine.md)),
so it writes its own, in the `oxide-script` crate. The crate has no
dependencies and knows nothing of pages; the engine gives scripts their access
to documents ([ADR 0006](0006-dom-for-scripts.md)).

- The parser is written by hand, by recursive descent, and pulls tokens from
  the lexer as it needs them. Only the parser knows whether a `/` divides or
  opens a regular expression.
- Strings are UTF-16, as the language counts them, so `length` and lone
  surrogates behave.
- A script using what is not read yet is refused with an error that says so,
  never read as something else.
- Nesting and tree height are bounded. The parser runs on a thread of its own,
  so that how much stack the caller has does not matter.
- The first interpreter walks the syntax tree and looks names up as it goes. A
  bytecode, a garbage collector and a compiler are separate later steps, to be
  taken on measurements.
- Objects and scopes live in lists and are named by their place in them. A
  script can tie them into any shape, and no Rust ownership or `unsafe` is
  involved. The price is that nothing is freed until the realm is, except a
  scope that no function was made inside.
- A script is stopped after too many steps or too much memory, and cannot catch
  that. Recursion that is too deep throws a `RangeError` it can catch. The
  interpreter measures the stack it has used, on a thread of its own, rather
  than guessing how large its frames are.
- Regular expressions are Oxide's own too. The language's have back references
  and lookbehind, which automaton-based libraries do not do, so a pattern is
  compiled to a small program and matched by backtracking over UTF-16, with the
  places to go back to kept in a list, not on the program's stack. The work
  counts as script steps and the list has a fixed limit. The price is that some
  patterns take exponential time until that limit ends them.
- Built-in functions are plain Rust functions. Whatever one does for each
  element counts as steps, so a script cannot hide work inside one call.
