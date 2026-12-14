//! Rules and declarations.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use crate::{
    condition::{self, Condition},
    container::ContainerQuery,
    media::MediaList,
    selector::{Selector, split_commas, trim},
    tokenizer::{Token, tokenize},
};

/// Deepest nesting of rules inside one another that is followed.
const MAX_NESTING: usize = 16;

#[derive(Debug, Clone, PartialEq)]
pub struct Declaration {
    /// Lower-case, except for custom properties, which are case-sensitive.
    pub name: String,
    pub value: Vec<Token>,
    pub important: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    /// Shared with the other rules that come of the same block, and with the
    /// `&` of those nested in it.
    pub selectors: Arc<[Selector]>,
    pub declarations: Vec<Declaration>,
    /// Enclosing `@media` conditions; all of them must match.
    pub media: Vec<Arc<MediaList>>,
    /// Enclosing `@supports` conditions; all of them must hold.
    pub supports: Vec<Arc<Condition<Support>>>,
    /// Enclosing `@container` queries; all of them must pass, for whoever
    /// computes styles to say.
    pub containers: Vec<Arc<ContainerQuery>>,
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
        let tokens = tokenize(source);
        let mut inside = Enclosing {
            repeats: tokens.len(),
            ..Enclosing::default()
        };
        rules(&tokens, &mut inside, &mut sheet);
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

/// What is around the rules being read.
#[derive(Default)]
struct Enclosing {
    /// The innermost style rule.
    style: Option<Parent>,
    /// How many more selectors rules may be given. A block split up by the
    /// rules nested in it repeats its own, which could otherwise multiply a
    /// long list many times over.
    repeats: usize,
    media: Vec<Arc<MediaList>>,
    supports: Vec<Arc<Condition<Support>>>,
    containers: Vec<Arc<ContainerQuery>>,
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

/// A style rule whose block is being read.
struct Parent {
    /// What its declarations, and those in at-rules inside it, style.
    selectors: Arc<[Selector]>,
    /// What `&` stands for in the style rules inside it, which cannot be a
    /// pseudo-element.
    nesting: Arc<[Selector]>,
}

fn at_keyword(token: &Token) -> Option<&str> {
    match token {
        Token::AtKeyword(name) => Some(name),
        _ => None,
    }
}

/// The contents of the braces that `tokens` starts with, and what follows.
fn braces(tokens: &[Token]) -> (&[Token], &[Token]) {
    let (block, rest) = tokens.split_at(block_len(tokens));
    let block = &block[1..];
    (
        block.strip_suffix(&[Token::RightBrace]).unwrap_or(block),
        rest,
    )
}

/// The rules of a sheet, or of an at-rule outside any style rule.
fn rules(mut tokens: &[Token], inside: &mut Enclosing, out: &mut Stylesheet) {
    while let Some(first) = tokens.first() {
        if matches!(
            first,
            Token::Whitespace | Token::Semicolon | Token::RightBrace
        ) {
            tokens = &tokens[1..];
            continue;
        }
        let name = at_keyword(first);
        // Scan the prelude up to its block, or `;` for a statement at-rule.
        let mut end = 0;
        while end < tokens.len() {
            match tokens[end] {
                Token::LeftBrace => break,
                Token::Semicolon if name.is_some() => break,
                _ => end += block_len(&tokens[end..]),
            }
        }
        if end >= tokens.len() {
            return;
        }
        let prelude = &tokens[..end];
        if tokens[end] == Token::Semicolon {
            // `@layer a, b;` sets the order of layers before they are filled.
            if name.is_some_and(|name| name.eq_ignore_ascii_case("layer")) {
                for part in split_commas(&prelude[1..]) {
                    if let Some(name) = layer_name(part) {
                        declare(&[inside.layer.clone(), name].concat(), out);
                    }
                }
            }
            tokens = &tokens[end + 1..];
            continue;
        }
        let (block, rest) = braces(&tokens[end..]);
        match name {
            Some(name) => at_rule(name, prelude, block, inside, out),
            None => style_rule(prelude, block, inside, out),
        }
        tokens = rest;
    }
}

/// An at-rule with a block.
fn at_rule(
    name: &str,
    prelude: &[Token],
    block: &[Token],
    inside: &mut Enclosing,
    out: &mut Stylesheet,
) {
    if inside.depth >= MAX_NESTING {
        return;
    }
    match name.to_ascii_lowercase().as_str() {
        "media" => {
            inside.media.push(Arc::new(MediaList::parse(&prelude[1..])));
            nested(block, inside, out);
            inside.media.pop();
        }
        "supports" => {
            let condition = condition::parse(&prelude[1..], &support);
            inside.supports.push(Arc::new(condition));
            nested(block, inside, out);
            inside.supports.pop();
        }
        "container" => {
            let query = ContainerQuery::parse(&prelude[1..]);
            inside.containers.push(Arc::new(query));
            nested(block, inside, out);
            inside.containers.pop();
        }
        "layer" => {
            let named = trim(&prelude[1..]);
            let name = if named.is_empty() {
                // Each unnamed block is a layer of its own. The space keeps
                // it apart from anything a sheet could write.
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
        _ => {}
    }
}

fn style_rule(prelude: &[Token], block: &[Token], inside: &mut Enclosing, out: &mut Stylesheet) {
    if inside.depth >= MAX_NESTING {
        return;
    }
    let selectors = match &inside.style {
        None => Selector::parse_list(prelude),
        Some(parent) => Selector::parse_nested_list(prelude, &parent.nesting),
    };
    let Some(selectors) = selectors else {
        return;
    };
    let selectors: Arc<[Selector]> = selectors.into();
    let nesting = if selectors.iter().any(|s| s.pseudo_element.is_some()) {
        let elements = selectors.iter().filter(|s| s.pseudo_element.is_none());
        elements.cloned().collect::<Vec<_>>().into()
    } else {
        selectors.clone()
    };
    let outer = inside.style.replace(Parent { selectors, nesting });
    nested(block, inside, out);
    inside.style = outer;
}

fn nested(block: &[Token], inside: &mut Enclosing, out: &mut Stylesheet) {
    inside.depth += 1;
    if inside.style.is_some() {
        style_block(block, inside, out);
    } else {
        rules(block, inside, out);
    }
    inside.depth -= 1;
}

/// The inside of a style rule, or of an at-rule within one: declarations, with
/// rules nested among them.
fn style_block(mut tokens: &[Token], inside: &mut Enclosing, out: &mut Stylesheet) {
    let mut pending = Vec::new();
    while let Some(first) = tokens.first() {
        if matches!(
            first,
            Token::Whitespace | Token::Semicolon | Token::RightBrace
        ) {
            tokens = &tokens[1..];
            continue;
        }
        // Only a custom property may have braces in its value. Anywhere else
        // they make what came before them the start of a rule.
        let custom = matches!(first, Token::Ident(name) if name.starts_with("--"));
        let mut end = 0;
        while end < tokens.len() && tokens[end] != Token::Semicolon {
            if tokens[end] == Token::LeftBrace && !custom {
                break;
            }
            end += block_len(&tokens[end..]);
        }
        if tokens.get(end) == Some(&Token::LeftBrace) {
            // What was declared before the rule comes before it in the cascade.
            give(&mut pending, inside, out);
            let (block, rest) = braces(&tokens[end..]);
            match at_keyword(first) {
                Some(name) => at_rule(name, &tokens[..end], block, inside, out),
                None => style_rule(&tokens[..end], block, inside, out),
            }
            tokens = rest;
        } else {
            pending.extend(declaration(&tokens[..end]));
            tokens = &tokens[(end + 1).min(tokens.len())..];
        }
    }
    give(&mut pending, inside, out);
}

/// Makes a rule of the declarations read so far.
fn give(pending: &mut Vec<Declaration>, inside: &mut Enclosing, out: &mut Stylesheet) {
    let declarations = std::mem::take(pending);
    let Some(parent) = &inside.style else {
        return;
    };
    let Some(left) = inside.repeats.checked_sub(parent.selectors.len()) else {
        return;
    };
    if declarations.is_empty() {
        return;
    }
    inside.repeats = left;
    out.rules.push(Rule {
        selectors: parent.selectors.clone(),
        declarations,
        media: inside.media.clone(),
        supports: inside.supports.clone(),
        containers: inside.containers.clone(),
        layer: (!inside.layer.is_empty()).then(|| inside.layer.as_slice().into()),
    });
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
    use crate::selector::Combinator;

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
                vec!["color"],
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

    /// The selectors of each rule, written back as `tag`, `.class` and `#id`,
    /// with `&` for one that was not written out.
    fn written(css: &str) -> Vec<String> {
        fn selector(selector: &Selector) -> String {
            let compound = |c: &crate::Compound| {
                let mut text = c.tag.clone().unwrap_or_default();
                text.extend(c.ids.iter().map(|id| format!("#{id}")));
                text.extend(c.classes.iter().map(|class| format!(".{class}")));
                text.extend(c.pseudos.iter().map(|_| "&"));
                text
            };
            let mut text = String::new();
            for (combinator, outer) in selector.context.iter().rev() {
                let sign = match combinator {
                    Combinator::Descendant => " ",
                    Combinator::Child => " > ",
                    Combinator::NextSibling => " + ",
                    Combinator::LaterSibling => " ~ ",
                };
                text = text + &compound(outer) + sign;
            }
            text + &compound(&selector.subject)
        }
        let sheet = Stylesheet::parse(css);
        let list = |rule: &Rule| rule.selectors.iter().map(selector).collect::<Vec<_>>();
        sheet.rules.iter().map(|r| list(r).join(", ")).collect()
    }

    #[test]
    fn nested_selectors_are_written_out_under_one_parent() {
        assert_eq!(
            written(
                ".a { .b { x: 1 } > .c { x: 1 } & + & { x: 1 } &.d, .e & { x: 1 }
                      ~ em { x: 1 } p& { x: 1 } }"
            ),
            [
                ".a .b",
                ".a > .c",
                ".a + .a",
                ".d.a, .e .a",
                ".a ~ em",
                "p.a"
            ]
        );
        assert_eq!(
            written("main > .a { .b { .c { x: 1 } } & .d { x: 1 } }"),
            ["main > .a .b .c", "main > .a .d"]
        );
        // A parent with ancestors of its own stays apart where it is not the
        // outermost part, and so does a list of parents.
        assert_eq!(written("a b { .c & { x: 1 } }"), [".c &"]);
        assert_eq!(written("a, .b { .c { x: 1 } }"), ["& .c"]);
        assert_eq!(written("div { span& { x: 1 } }"), ["span&"]);
    }

    #[test]
    fn declarations_and_nested_rules_keep_their_order() {
        let sheet = Stylesheet::parse(
            "a { p: 1; b { q: 1 } r: 1; @media print { s: 1; c { t: 1 } } u: 1;
                 --v: { w: 1 }; x:hover { y: 1 } }",
        );
        let rules: Vec<(usize, &str, usize)> = sheet
            .rules
            .iter()
            .map(|r| {
                let depth = r.selectors[0].context.len();
                (depth, r.declarations[0].name.as_str(), r.media.len())
            })
            .collect();
        assert_eq!(
            rules,
            [
                (0, "p", 0),
                (1, "q", 0),
                (0, "r", 0),
                (0, "s", 1),
                (1, "t", 1),
                (0, "u", 0),
                (1, "y", 0),
            ]
        );
        // The custom property keeps its braces and is not taken for a rule.
        assert_eq!(sheet.rules[5].declarations[1].name, "--v");
    }

    #[test]
    fn nesting_cannot_be_made_to_grow_without_bound() {
        let selectors = |css: &str| {
            let sheet = Stylesheet::parse(css);
            sheet.rules.iter().map(|r| r.selectors.len()).sum::<usize>()
        };
        // Lists inside lists, each naming the one before it.
        let lists = "a, b { & & & & { ".repeat(12) + "x: 1" + &"}".repeat(24);
        assert!(selectors(&lists) < 20);
        // A long list repeated by everything that splits its block up.
        let long = "a,".repeat(2000) + "a {" + &"b {} x: 1;".repeat(2000) + "}";
        assert!(selectors(&long) <= tokenize(&long).len());
        // And nothing may be nested in it.
        assert_eq!(selectors(&("a,".repeat(2000) + "a { b { x: 1 } }")), 0);
        Stylesheet::parse(&"a {".repeat(10_000));
        Stylesheet::parse(&"& > & {".repeat(10_000));
    }
}
