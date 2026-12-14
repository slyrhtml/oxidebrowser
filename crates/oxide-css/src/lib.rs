//! CSS tokenizing and parsing: rules, selectors, declarations and media
//! queries. Values stay as token lists; `oxide-style` interprets them.
//!
//! Style rules may nest in one another. Skipped entirely: `@import`,
//! `@font-face`, `@keyframes`, and at-rules other than `@media`, `@supports`,
//! `@layer` and `@container`.

mod condition;
mod container;
mod media;
mod parser;
mod selector;
mod tokenizer;

pub use condition::Condition;
pub use container::{ContainerQuery, ContainerSize};
pub use media::{MediaContext, MediaList};
pub use parser::{Declaration, LayerName, Rule, Stylesheet, Support, parse_declarations};
pub use selector::{
    AttributeMatch, AttributeSelector, Combinator, Compound, PseudoClass, PseudoElement, Relative,
    Selector, Specificity,
};
pub use tokenizer::{Token, tokenize};
