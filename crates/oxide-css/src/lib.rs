//! CSS tokenizing and parsing: rules, selectors, declarations and media
//! queries. Values stay as token lists; `oxide-style` interprets them.
//!
//! Skipped entirely: `@import`, `@supports`, `@font-face`, `@keyframes`, other
//! at-rules except `@media`, and nested style rules.

mod condition;
mod media;
mod parser;
mod selector;
mod tokenizer;

pub use media::{MediaContext, MediaList};
pub use parser::{Declaration, Rule, Stylesheet, parse_declarations};
pub use selector::{
    AttributeMatch, AttributeSelector, Combinator, Compound, PseudoClass, PseudoElement, Selector,
    Specificity,
};
pub use tokenizer::{Token, tokenize};
