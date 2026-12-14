# ADR 0005: Oxide Script

Status: accepted.

Oxide runs no one else's JavaScript engine ([ADR 0001](0001-independent-engine.md)),
so it writes its own, in the `oxide-script` crate. The crate has no
dependencies and knows nothing of pages; the engine will give scripts their
access to documents.

- The parser is written by hand, by recursive descent, and pulls tokens from
  the lexer as it needs them. Only the parser knows whether a `/` divides or
  opens a regular expression.
- Strings are UTF-16, as the language counts them, so `length` and lone
  surrogates behave.
- A script using what is not read yet is refused with an error that says so,
  never read as something else.
- Nesting and tree height are bounded. The parser runs on a thread of its own,
  so that how much stack the caller has does not matter.
- The first interpreter will walk the syntax tree. A bytecode, a garbage
  collector and a compiler are separate later steps, to be taken on
  measurements.
