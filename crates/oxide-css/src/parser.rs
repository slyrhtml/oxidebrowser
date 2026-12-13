//! Rules and declarations.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use crate::{
    condition::{self, Condition},
    media::MediaList,
    selector::{Selector, split_commas, trim},
    tokenizer::{Token, tokenize},
};

/// Deepest nesting of `@media`, `@supports` and `@layer` that is followed.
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
    /// Enclosing `@supports` conditions; all of them must hold.
    pub supports: Vec<Arc<Condition<Support>>>,
    /// The cascade layer the rule is in.
    pub layer: Option<LayerName>,
}

/// A cascade layer's name, outermost part first.
pub type LayerName = Arc<[Arc<str>]>;

/// What one part of an `@supports` condition asks.
#[derive(Debug, Clone, PartialEq)]
pub enum Support {
    /// Whether a declaration is understood, which is for whoever computes
    /// styles to say.
    Declaration(Declaration),
    /// Whether a selector is, which is known on parsing.
    Selector(bool),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
    /// The layers in the order the sheet first names them, which decides which
    /// of them wins.
    pub layers: Vec<LayerName>,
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
        rules(&tokenize(source), &mut Enclosing::default(), &mut sheet);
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

/// The at-rules around the rules being read.
#[derive(Default)]
struct Enclosing {
    media: Vec<Arc<MediaList>>,
    supports: Vec<Arc<Condition<Support>>>,
    layer: Vec<Arc<str>>,
    depth: usize,
}

/// A layer name as written, such as `base.reset`.
fn layer_name(tokens: &[Token]) -> Option<Vec<Arc<str>>> {
    let mut parts = Vec::new();
    for (i, token) in trim(tokens).iter().enumerate() {
        match token {
            Token::Ident(word) if i % 2 == 0 => parts.push(word.as_str().into()),
            Token::Delim('.') if i % 2 == 1 => {}
            _ => return None,
        }
    }
    (!parts.is_empty() && parts.len() <= MAX_NESTING).then_some(parts)
}

/// Notes a layer, and those around it, the first time each is named.
fn declare(layer: &[Arc<str>], out: &mut Stylesheet) {
    for end in 1..=layer.len() {
        let name = &layer[..end];
        if !out.layers.iter().any(|known| **known == *name) {
            out.layers.push(name.into());
        }
    }
}

/// One test of an `@supports` condition.
fn support(function: Option<&str>, tokens: &[Token]) -> Condition<Support> {
    match function {
        None => declaration(tokens).map_or(Condition::Unknown, |d| {
            Condition::Test(Support::Declaration(d))
        }),
        Some(name) if name.eq_ignore_ascii_case("selector") => {
            Condition::Test(Support::Selector(Selector::parse_list(tokens).is_some()))
        }
        Some(_) => Condition::Unknown,
    }
}

fn rules(mut tokens: &[Token], inside: &mut Enclosing, out: &mut Stylesheet) {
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
            // `@layer a, b;` sets the order of layers before they are filled.
            if at_rule.is_some_and(|name| name.eq_ignore_ascii_case("layer")) {
                for part in split_commas(&tokens[1..end]) {
                    if let Some(name) = layer_name(part) {
                        declare(&[inside.layer.clone(), name].concat(), out);
                    }
                }
            }
            tokens = &tokens[end + 1..];
            continue;
        }
        let len = block_len(&tokens[end..]);
        let block = &tokens[end + 1..end + len];
        let block = block.strip_suffix(&[Token::RightBrace]).unwrap_or(block);
        let prelude = &tokens[..end];
        match at_rule.map(str::to_ascii_lowercase).as_deref() {
            Some("media") if inside.depth < MAX_NESTING => {
                inside.media.push(Arc::new(MediaList::parse(&prelude[1..])));
                nested(block, inside, out);
                inside.media.pop();
            }
            Some("supports") if inside.depth < MAX_NESTING => {
                let condition = condition::parse(&prelude[1..], &support);
                inside.supports.push(Arc::new(condition));
                nested(block, inside, out);
                inside.supports.pop();
            }
            Some("layer") if inside.depth < MAX_NESTING => {
                let named = trim(&prelude[1..]);
                let name = if named.is_empty() {
                    // Each unnamed block is a layer of its own. The space
                    // keeps it apart from anything a sheet could write.
                    static NEXT: AtomicU64 = AtomicU64::new(0);
                    let number = NEXT.fetch_add(1, Ordering::Relaxed);
                    Some(vec![format!(" {number}").into()])
                } else {
                    layer_name(named)
                };
                if let Some(name) = name {
                    let outer = inside.layer.len();
                    inside.layer.extend(name);
                    declare(&inside.layer, out);
                    nested(block, inside, out);
                    inside.layer.truncate(outer);
                }
            }
            Some(_) => {}
            None => {
                if let Some(selectors) = Selector::parse_list(prelude) {
                    let declarations = declarations(block);
                    if !declarations.is_empty() {
                        out.rules.push(Rule {
                            selectors,
                            declarations,
                            media: inside.media.clone(),
                            supports: inside.supports.clone(),
                            layer: (!inside.layer.is_empty())
                                .then(|| inside.layer.as_slice().into()),
                        });
                    }
                }
            }
        }
        tokens = &tokens[end + len..];
    }
}

fn nested(block: &[Token], inside: &mut Enclosing, out: &mut Stylesheet) {
    inside.depth += 1;
    rules(block, inside, out);
    inside.depth -= 1;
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

    #[test]
    fn layers_and_supports_are_kept_with_their_rules() {
        let sheet = Stylesheet::parse(
            "@layer reset, theme.dark;
             @layer theme { a { top: 0 } @layer dark { b { top: 0 } } }
             @supports (display: grid) and selector(a > b) { c { top: 0 } }
             @layer { d { top: 0 } }",
        );
        let names: Vec<String> = sheet.layers.iter().map(|l| l.join(".")).collect();
        assert_eq!(names[..3], ["reset", "theme", "theme.dark"]);
        assert_eq!(names.len(), 4);
        let layer = |i: usize| sheet.rules[i].layer.as_ref().map(|l| l.join("."));
        assert_eq!(layer(0).as_deref(), Some("theme"));
        assert_eq!(layer(1).as_deref(), Some("theme.dark"));
        assert_eq!(layer(2), None);
        assert_eq!(sheet.rules[2].supports.len(), 1);
    }
}
