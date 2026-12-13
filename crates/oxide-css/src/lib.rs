//! CSS tokenizing and parsing: rules, selectors, declarations and media
//! queries. Values stay as token lists; `oxide-style` interprets them.
//!
//! Skipped entirely: `@import`, `@font-face`, `@keyframes`, at-rules other
//! than `@media`, `@supports` and `@layer`, and nested style rules.

mod condition;
mod media;
mod parser;
mod selector;
mod tokenizer;

pub use condition::Condition;
pub use media::{MediaContext, MediaList};
pub use parser::{Declaration, LayerName, Rule, Stylesheet, Support, parse_declarations};
pub use selector::{
    AttributeMatch, AttributeSelector, Combinator, Compound, PseudoClass, PseudoElement, Selector,
    Specificity,
};
pub use tokenizer::{Token, tokenize};
