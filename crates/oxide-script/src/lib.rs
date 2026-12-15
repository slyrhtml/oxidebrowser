//! Oxide Script, Oxide's own JavaScript engine: a parser and a tree-walking
//! interpreter.
//!
//! ```
//! let mut realm = oxide_script::Realm::new();
//! assert_eq!(realm.run("[1, 2, 3].map(n => n * n)"), Ok("[ 1, 4, 9 ]".to_owned()));
//! ```
//!
//! It understands a subset of the language: the expressions and statements of
//! ES5 with labels, getters and setters, `let` and `const`, arrow functions,
//! template literals, default and rest parameters, spread, shorthand and
//! computed object keys, methods, `**`, `?.`, `??`, the logical assignments,
//! destructuring, classes with private names, tagged templates, `async`
//! functions, modules and regular expressions. Of the standard library there is
//! the everyday part of
//! `Object`, `Function`, `Array`, `String`, `Number`, `Boolean`, `Math`, the
//! errors, `JSON`, `Promise`, `queueMicrotask` and `console`.
//!
//! Where modules come from is for the program running a realm to say; see
//! [`Modules`].
//!
//! Not yet read, and reported as such: generators, `for await`, `await`
//! outside functions, `with`, `BigInt`, `static` blocks and escapes in
//! identifiers. Regular expressions have no `v` flag or `\p{...}`. There is no
//! `eval`, and local time on a `Date` is UTC. Some errors the standard
//! requires before a script runs, such as declaring a `let` name twice in a
//! function, are not reported.
//!
//! Scripts are stopped when they run too long or hold too much; see
//! [`Limits`]. Nothing is collected: what a realm makes, it keeps.

mod ast;
mod builtins;
#[cfg(test)]
mod collection_tests;
#[cfg(test)]
mod date_tests;
mod eval;
mod host;
#[cfg(test)]
mod iterator_tests;
mod lexer;
#[cfg(test)]
mod module_tests;
mod modules;
mod ops;
mod parser;
mod property;
mod realm;
mod regexp;
#[cfg(test)]
mod regexp_tests;
#[cfg(test)]
mod runs;
#[cfg(test)]
mod symbol_tests;
#[cfg(test)]
mod tests;
mod value;

pub use ast::*;
pub use host::{Host, HostValue};
pub use modules::{ModuleSource, Modules};
pub use parser::{parse, parse_module};
pub use realm::{Level, Limit, Limits, Realm, ScriptError};

/// Why a script could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    pub message: String,
    /// Counted from 1.
    pub line: u32,
    /// Counted from 1, in characters.
    pub column: u32,
    /// The script may well be right: it uses a part of the language that
    /// Oxide Script does not read yet.
    pub unsupported: bool,
}

impl std::fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.column, self.message)
    }
}

impl std::error::Error for SyntaxError {}
