//! Boxes a stylesheet adds with `::before` and `::after`.

use std::sync::Arc;

use oxide_css::{Declaration, Token};
use oxide_dom::Element;

use crate::{ComputedStyle, CustomProperties, substitute, uses_var};

/// The most text one `content` value may produce.
const MAX_CONTENT: usize = 1024;

/// A box that no element in the document stands for.
#[derive(Debug, Clone)]
pub struct Generated {
    pub style: Arc<ComputedStyle>,
    /// May be empty, for a box that is only there to be styled.
    pub text: String,
}

/// The text of the winning `content` declaration. `None` if there is to be no
/// box: nothing sets one, or it is `none`, or it uses a part not supported,
/// such as counters and pictures.
pub(crate) fn content(
    declarations: &[&Declaration],
    element: &Element,
    custom: &CustomProperties,
) -> Option<String> {
    for declaration in declarations.iter().rev() {
        if declaration.name != "content" {
            continue;
        }
        let mut substituted = Vec::new();
        let value = if uses_var(&declaration.value) {
            substitute(&declaration.value, custom, 0, &mut substituted)?;
            &substituted
        } else {
            &declaration.value
        };
        // An invalid declaration is dropped, leaving an earlier one.
        if let Some(parsed) = parse(value, element) {
            return parsed;
        }
    }
    None
}

/// `None` if the value cannot be read, and `Some(None)` if it asks for no box.
fn parse(value: &[Token], element: &Element) -> Option<Option<String>> {
    let mut tokens = value.iter().filter(|t| **t != Token::Whitespace);
    let mut text = String::new();
    let mut parts = 0;
    while let Some(token) = tokens.next() {
        match token {
            Token::String(string) => text.push_str(string),
            Token::Function(name) if name.eq_ignore_ascii_case("attr") => {
                let Some(Token::Ident(attribute)) = tokens.next() else {
                    return None;
                };
                if tokens.next() != Some(&Token::RightParen) {
                    return None;
                }
                text.push_str(element.attr(&attribute.to_ascii_lowercase()).unwrap_or(""));
            }
            Token::Ident(word) => match word.to_ascii_lowercase().as_str() {
                "none" | "normal" if parts == 0 => return Some(None),
                "open-quote" => text.push('\u{201C}'),
                "close-quote" => text.push('\u{201D}'),
                "no-open-quote" | "no-close-quote" => {}
                _ => return None,
            },
            // What follows is how to read the content aloud.
            Token::Delim('/') if parts > 0 => break,
            _ => return None,
        }
        parts += 1;
    }
    // Icon fonts draw with private characters. Web fonts are not loaded, so
    // they would show as empty boxes.
    let text = text
        .chars()
        .filter(|&c| !matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{10FFFF}'))
        .take(MAX_CONTENT)
        .collect();
    (parts > 0).then_some(Some(text))
}
