//! Oxide Script, Oxide's own JavaScript engine. So far it reads scripts into a
//! syntax tree; nothing is run yet.
//!
//! It understands a subset of the language: the expressions and statements of
//! ES5 with labels, getters and setters, regular expression literals (whose
//! patterns are kept, not checked), `let` and `const`, arrow functions,
//! template literals, default and rest parameters, spread, shorthand and
//! computed object keys, methods, `**`, `?.`, `??` and the logical
//! assignments.
//!
//! Not yet read, and reported as such: classes, destructuring, `async` and
//! `await`, generators, modules, `with`, tagged templates, `BigInt`, private
//! names and escapes in identifiers. Some errors the standard requires before
//! a script runs, such as declaring a `let` name twice, are not reported yet.

mod ast;
mod lexer;
mod parser;
#[cfg(test)]
mod tests;

pub use ast::*;
pub use parser::parse;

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
