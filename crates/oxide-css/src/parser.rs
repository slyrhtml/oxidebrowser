//! Rules and declarations.

use std::sync::Arc;

use crate::{
    media::MediaList,
    selector::{Selector, trim},
    tokenizer::{Token, tokenize},
};

/// Deepest `@media` nesting that is followed.
const MAX_NESTING: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct Declaration {
    /// Lower-case, except for custom properties, which are case-sensitive.
    pub name: String,
    pub value: Vec<Token>,
    pub important: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
    /// Enclosing `@media` conditions; all of them must match.
    pub media: Vec<Arc<MediaList>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
}

impl Stylesheet {
    /// Replaces the addresses in `url()`, for a sheet whose relative ones are
    /// not relative to the document. `resolve` returning `None` keeps one.
    pub fn resolve_urls(&mut self, resolve: impl Fn(&str) -> Option<String>) {
        for rule in &mut self.rules {
            for declaration in &mut rule.declarations {
                let mut in_url = false;
                for token in &mut declaration.value {
                    match token {
                        Token::Url(url) => {
                            if let Some(resolved) = resolve(url) {
                                *url = resolved;
                            }
                        }
                        Token::Function(name) => in_url = name == "url",
                        Token::String(url) if in_url => {
                            if let Some(resolved) = resolve(url) {
                                *url = resolved;
                            }
                        }
                        Token::RightParen => in_url = false,
                        _ => {}
                    }
                }
            }
        }
    }

    /// Never fails: anything not understood is skipped.
    pub fn parse(source: &str) -> Self {
        let mut sheet = Self::default();
        rules(&tokenize(source), &mut Vec::new(), &mut sheet);
        sheet
    }
}

/// Parses the contents of a `style` attribute.
pub fn parse_declarations(source: &str) -> Vec<Declaration> {
    declarations(&tokenize(source))
}

/// Length of the item starting at `tokens[0]`: a single token, or a whole
/// bracketed block.
pub(crate) fn block_len(tokens: &[Token]) -> usize {
    let mut depth = 0usize;
    for (i, token) in tokens.iter().enumerate() {
        match token {
            Token::LeftBrace | Token::LeftParen | Token::LeftBracket | Token::Function(_) => {
                depth += 1;
            }
            Token::RightBrace | Token::RightParen | Token::RightBracket => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
        if depth == 0 {
            return i + 1;
        }
    }
    tokens.len()
}

fn rules(mut tokens: &[Token], media: &mut Vec<Arc<MediaList>>, out: &mut Stylesheet) {
    while let Some(first) = tokens.first() {
        if matches!(
            first,
            Token::Whitespace | Token::Semicolon | Token::RightBrace
        ) {
            tokens = &tokens[1..];
            continue;
        }
        let at_rule = match first {
            Token::AtKeyword(name) => Some(name.as_str()),
            _ => None,
        };
        // Scan the prelude up to its block, or `;` for a statement at-rule.
        let mut end = 0;
        while end < tokens.len() {
            match tokens[end] {
                Token::LeftBrace => break,
                Token::Semicolon if at_rule.is_some() => break,
                _ => end += block_len(&tokens[end..]),
            }
        }
        if end >= tokens.len() {
            return;
        }
        if tokens[end] == Token::Semicolon {
            tokens = &tokens[end + 1..];
            continue;
        }
        let len = block_len(&tokens[end..]);
        let block = &tokens[end + 1..end + len];
        let block = block.strip_suffix(&[Token::RightBrace]).unwrap_or(block);
        let prelude = &tokens[..end];
        match at_rule {
            Some("media") if media.len() < MAX_NESTING => {
                media.push(Arc::new(MediaList::parse(&prelude[1..])));
                rules(block, media, out);
                media.pop();
            }
            Some(_) => {}
            None => {
                if let Some(selectors) = Selector::parse_list(prelude) {
                    let declarations = declarations(block);
                    if !declarations.is_empty() {
                        out.rules.push(Rule {
                            selectors,
                            declarations,
                            media: media.clone(),
                        });
                    }
                }
            }
        }
        tokens = &tokens[end + len..];
    }
}

fn declarations(mut tokens: &[Token]) -> Vec<Declaration> {
    let mut out = Vec::new();
    while !tokens.is_empty() {
        let mut end = 0;
        while end < tokens.len() && tokens[end] != Token::Semicolon {
            let braced = tokens[end] == Token::LeftBrace;
            end += block_len(&tokens[end..]);
            // A nested rule ends at its block, not at a semicolon.
            if braced {
                break;
            }
        }
        out.extend(declaration(&tokens[..end]));
        let skip = usize::from(tokens.get(end) == Some(&Token::Semicolon));
        tokens = &tokens[end + skip..];
    }
    out
}

fn declaration(tokens: &[Token]) -> Option<Declaration> {
    let tokens = trim(tokens);
    let (Token::Ident(name), rest) = tokens.split_first()? else {
        return None;
    };
    let rest = trim(rest);
    let mut value = trim(rest.strip_prefix(&[Token::Colon])?);
    let mut important = false;
    if let Some((Token::Ident(word), before)) = value.split_last()
        && word.eq_ignore_ascii_case("important")
        && let Some(before) = trim(before).strip_suffix(&[Token::Delim('!')])
    {
        important = true;
        value = trim(before);
    }
    let custom = name.starts_with("--");
    if value
        .iter()
        .any(|t| matches!(t, Token::BadString) || (!custom && matches!(t, Token::LeftBrace)))
    {
        return None;
    }
    Some(Declaration {
        name: if custom {
            name.clone()
        } else {
            name.to_ascii_lowercase()
        },
        value: value.to_vec(),
        important,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(sheet: &Stylesheet) -> Vec<Vec<&str>> {
        sheet
            .rules
            .iter()
            .map(|r| r.declarations.iter().map(|d| d.name.as_str()).collect())
            .collect()
    }

    #[test]
    fn rules_and_recovery() {
        let sheet = Stylesheet::parse(
            "@charset 'utf-8'; @import url(x.css);
             <!-- a { COLOR: red ! IMPORTANT ; broken; : x; margin: 0 } -->
             @font-face { font-family: x }
             b:bogus { color: red }
             @media screen { @media (min-width: 1px) { c { --Foo: { a } ; top: 1px } } d {} }
             e { x { color: red } width: 1px; content: ';}' }
             f { height: 1px",
        );
        assert_eq!(
            names(&sheet),
            [
                vec!["color", "margin"],
                vec!["--Foo", "top"],
                vec!["width", "content"],
                vec!["height"],
            ]
        );
        assert!(sheet.rules[0].declarations[0].important);
        assert_eq!(sheet.rules[1].media.len(), 2);
    }

    #[test]
    fn style_attribute() {
        let list = parse_declarations("color: #fff; width :10px!important");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].value, [Token::Hash("fff".into())]);
        assert_eq!(list[1].value, [Token::Dimension(10.0, "px".into())]);
    }

    #[test]
    fn hostile_input_does_not_panic() {
        for input in [
            "{", "}}}}", "a{b:url(", "@media {", "'", "a{b:\\", "/*", "@", "#",
        ] {
            Stylesheet::parse(input);
        }
        Stylesheet::parse(&"@media screen {".repeat(10_000));
        Stylesheet::parse(&"a{b:(".repeat(10_000));
    }
}
