//! HTML decoding, tokenizing and tree building.
//!
//! This follows the shape of the WHATWG algorithm but implements a subset of
//! it. Notably missing: the adoption agency algorithm (mis-nested formatting
//! elements), table foster parenting, `<template>` contents, SVG and MathML
//! namespaces, and script-data escape states. Parsing never fails.

mod encoding;
mod entities;
mod serialize;
mod tokenizer;
mod tree;

pub use encoding::decode;
pub use serialize::serialize;
pub use tree::{MAX_DEPTH, parse, parse_fragment, parse_scripting};
