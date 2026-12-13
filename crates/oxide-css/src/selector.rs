//! Selector parsing. Matching lives in `oxide-style`.

use crate::tokenizer::Token;

/// (ids, classes and attributes and pseudo-classes, types)
pub type Specificity = (u32, u32, u32);

/// Longest selector accepted, in compound parts.
const MAX_PARTS: usize = 32;
/// Deepest `:is()`, `:where()` and `:not()` may nest. Each level can multiply
/// the work of matching by the depth of the document.
const MAX_NESTING: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combinator {
    Descendant,
    Child,
    NextSibling,
    LaterSibling,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttributeMatch {
    Exists,
    Equals(String),
    Prefix(String),
    Suffix(String),
    Substring(String),
    Word(String),
    Dash(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeSelector {
    pub name: String,
    pub matcher: AttributeMatch,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PseudoClass {
    Root,
    Link,
    Empty,
    /// `an+b`, counting from the start or the end, optionally among siblings
    /// of the same type only.
    Nth {
        a: i32,
        b: i32,
        from_end: bool,
        of_type: bool,
    },
    OnlyChild,
    Not(Vec<Selector>),
    /// `:is()` and `:where()`.
    Any(Vec<Selector>),
    /// Valid, but never matches: interaction states, `:visited` and
    /// pseudo-elements other than `::before` and `::after` are not supported
    /// yet.
    Never,
    /// `::before` or `::after` anywhere but the end of a selector, where it
    /// matches nothing. At the end it becomes [`Selector::pseudo_element`].
    Element(PseudoElement),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PseudoElement {
    Before,
    After,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Compound {
    /// `None` for the universal selector.
    pub tag: Option<String>,
    pub ids: Vec<String>,
    pub classes: Vec<String>,
    pub attributes: Vec<AttributeSelector>,
    pub pseudos: Vec<PseudoClass>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Selector {
    /// The compound that the matched element itself must satisfy.
    pub subject: Compound,
    /// Further conditions, walking away from the subject.
    pub context: Vec<(Combinator, Compound)>,
    pub specificity: Specificity,
    /// The part of the matched element that is styled, if not the element.
    pub pseudo_element: Option<PseudoElement>,
}

impl Selector {
    /// Parses a comma-separated list. `None` if any selector is invalid, which
    /// per the standard invalidates the whole rule.
    pub fn parse_list(tokens: &[Token]) -> Option<Vec<Selector>> {
        split_commas(tokens)
            .into_iter()
            .map(|part| Selector::parse(part, 0))
            .collect()
    }

    /// `depth` counts the pseudo-classes this selector is an argument of.
    fn parse(tokens: &[Token], depth: usize) -> Option<Selector> {
        let tokens = trim(tokens);
        let mut pos = 0;
        let mut specificity = (0, 0, 0);
        let mut parts = vec![compound(tokens, &mut pos, &mut specificity, depth)?];
        let mut combinators = Vec::new();
        while pos < tokens.len() {
            let mut combinator = None;
            while let Some(token) = tokens.get(pos) {
                match token {
                    Token::Whitespace => {
                        combinator.get_or_insert(Combinator::Descendant);
                    }
                    Token::Delim(c @ ('>' | '+' | '~'))
                        if matches!(combinator, None | Some(Combinator::Descendant)) =>
                    {
                        combinator = Some(match c {
                            '>' => Combinator::Child,
                            '+' => Combinator::NextSibling,
                            _ => Combinator::LaterSibling,
                        });
                    }
                    _ => break,
                }
                pos += 1;
            }
            combinators.push(combinator?);
            parts.push(compound(tokens, &mut pos, &mut specificity, depth)?);
            if parts.len() > MAX_PARTS {
                return None;
            }
        }
        let mut subject = parts.pop()?;
        let pseudo_element = subject.pseudos.iter().find_map(|p| match p {
            PseudoClass::Element(which) => Some(*which),
            _ => None,
        });
        subject
            .pseudos
            .retain(|p| !matches!(p, PseudoClass::Element(_)));
        let context = combinators
            .into_iter()
            .rev()
            .zip(parts.into_iter().rev())
            .collect();
        Some(Selector {
            subject,
            context,
            specificity,
            pseudo_element,
        })
    }
}

pub(crate) fn split_commas(tokens: &[Token]) -> Vec<&[Token]> {
    let mut depth = 0usize;
    let mut parts = Vec::new();
    let mut start = 0;
    for (i, token) in tokens.iter().enumerate() {
        match token {
            Token::Function(_) | Token::LeftParen | Token::LeftBracket => depth += 1,
            Token::RightParen | Token::RightBracket => depth = depth.saturating_sub(1),
            Token::Comma if depth == 0 => {
                parts.push(&tokens[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&tokens[start..]);
    parts
}

pub(crate) fn trim(mut tokens: &[Token]) -> &[Token] {
    while let [Token::Whitespace, rest @ ..] = tokens {
        tokens = rest;
    }
    while let [rest @ .., Token::Whitespace] = tokens {
        tokens = rest;
    }
    tokens
}

fn compound(
    tokens: &[Token],
    pos: &mut usize,
    spec: &mut Specificity,
    depth: usize,
) -> Option<Compound> {
    let mut out = Compound::default();
    let start = *pos;
    match tokens.get(*pos) {
        Some(Token::Ident(name)) => {
            out.tag = Some(name.to_ascii_lowercase());
            spec.2 += 1;
            *pos += 1;
        }
        Some(Token::Delim('*')) => *pos += 1,
        _ => {}
    }
    loop {
        match tokens.get(*pos) {
            Some(Token::Hash(id)) => {
                out.ids.push(id.clone());
                spec.0 += 1;
                *pos += 1;
            }
            Some(Token::Delim('.')) => {
                let Some(Token::Ident(class)) = tokens.get(*pos + 1) else {
                    return None;
                };
                out.classes.push(class.clone());
                spec.1 += 1;
                *pos += 2;
            }
            Some(Token::LeftBracket) => {
                let len = tokens[*pos..]
                    .iter()
                    .position(|t| *t == Token::RightBracket)?;
                out.attributes
                    .push(attribute(&tokens[*pos + 1..*pos + len])?);
                spec.1 += 1;
                *pos += len + 1;
            }
            Some(Token::Colon) => {
                *pos += 1;
                out.pseudos.push(pseudo(tokens, pos, spec, depth)?);
            }
            _ => break,
        }
    }
    (*pos > start).then_some(out)
}

fn attribute(tokens: &[Token]) -> Option<AttributeSelector> {
    let tokens: Vec<&Token> = tokens.iter().filter(|t| **t != Token::Whitespace).collect();
    let Some(Token::Ident(name)) = tokens.first() else {
        return None;
    };
    let name = name.to_ascii_lowercase();
    let value = |t: &Token| match t {
        Token::Ident(v) | Token::String(v) => Some(v.clone()),
        _ => None,
    };
    // A trailing `i` or `s` case flag is accepted and ignored.
    let matcher = match &tokens[1..] {
        [] => AttributeMatch::Exists,
        [Token::Delim('='), v, ..] => AttributeMatch::Equals(value(v)?),
        [Token::Delim(op), Token::Delim('='), v, ..] => {
            let v = value(v)?;
            match op {
                '^' => AttributeMatch::Prefix(v),
                '$' => AttributeMatch::Suffix(v),
                '*' => AttributeMatch::Substring(v),
                '~' => AttributeMatch::Word(v),
                '|' => AttributeMatch::Dash(v),
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(AttributeSelector { name, matcher })
}

fn pseudo(
    tokens: &[Token],
    pos: &mut usize,
    spec: &mut Specificity,
    depth: usize,
) -> Option<PseudoClass> {
    let element = tokens.get(*pos) == Some(&Token::Colon);
    if element {
        *pos += 1;
    }
    let token = tokens.get(*pos)?;
    *pos += 1;
    match token {
        Token::Ident(name) => {
            let name = name.to_ascii_lowercase();
            // These pseudo-elements may be written with one colon.
            if element
                || matches!(
                    name.as_str(),
                    "before" | "after" | "first-line" | "first-letter"
                )
            {
                spec.2 += 1;
                return Some(match name.as_str() {
                    "before" => PseudoClass::Element(PseudoElement::Before),
                    "after" => PseudoClass::Element(PseudoElement::After),
                    _ => PseudoClass::Never,
                });
            }
            spec.1 += 1;
            let nth = |a, b, from_end, of_type| PseudoClass::Nth {
                a,
                b,
                from_end,
                of_type,
            };
            Some(match name.as_str() {
                "root" => PseudoClass::Root,
                "link" | "any-link" => PseudoClass::Link,
                "empty" => PseudoClass::Empty,
                "first-child" => nth(0, 1, false, false),
                "last-child" => nth(0, 1, true, false),
                "first-of-type" => nth(0, 1, false, true),
                "last-of-type" => nth(0, 1, true, true),
                "only-child" => PseudoClass::OnlyChild,
                "visited" | "hover" | "active" | "focus" | "focus-visible" | "focus-within"
                | "target" | "checked" | "disabled" | "enabled" | "indeterminate" | "invalid"
                | "valid" | "required" | "placeholder-shown" | "popover-open" | "modal"
                | "open" | "fullscreen" | "autofill" | "-webkit-autofill" | "user-invalid"
                | "user-valid" | "read-only" | "read-write" | "optional" | "default"
                | "in-range" | "out-of-range" | "host" => PseudoClass::Never,
                _ => return None,
            })
        }
        Token::Function(name) => {
            let mut open = 1usize;
            let start = *pos;
            while open > 0 {
                match tokens.get(*pos)? {
                    Token::Function(_) | Token::LeftParen => open += 1,
                    Token::RightParen => open -= 1,
                    _ => {}
                }
                *pos += 1;
            }
            let inner = trim(&tokens[start..*pos - 1]);
            if element {
                spec.2 += 1;
                return Some(PseudoClass::Never);
            }
            match name.as_str() {
                "not" | "is" | "where" if depth < MAX_NESTING => {
                    let parse = |part| {
                        Selector::parse(part, depth + 1).filter(|s| s.pseudo_element.is_none())
                    };
                    let parts = split_commas(inner).into_iter();
                    // `:is()` and `:where()` pass over what they do not
                    // understand. `:not()` cannot.
                    let list: Vec<Selector> = if name == "not" {
                        parts.map(parse).collect::<Option<_>>()?
                    } else {
                        parts.filter_map(parse).collect()
                    };
                    let best = list.iter().map(|s| s.specificity).max();
                    if let Some(best) = best.filter(|_| name != "where") {
                        spec.0 += best.0;
                        spec.1 += best.1;
                        spec.2 += best.2;
                    }
                    Some(if name == "not" {
                        PseudoClass::Not(list)
                    } else {
                        PseudoClass::Any(list)
                    })
                }
                // There are no shadow trees to be the host of.
                "host" | "host-context" => Some(PseudoClass::Never),
                "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                    let (a, b) = an_plus_b(inner)?;
                    spec.1 += 1;
                    Some(PseudoClass::Nth {
                        a,
                        b,
                        from_end: name.contains("last"),
                        of_type: name.ends_with("of-type"),
                    })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Parses the `an+b` microsyntax.
fn an_plus_b(tokens: &[Token]) -> Option<(i32, i32)> {
    // Rebuilding the text is simpler than matching every tokenization of it.
    let mut text = String::new();
    for token in tokens {
        match token {
            Token::Ident(s) => text.push_str(s),
            Token::Number(n) => text.push_str(&signed(*n, &text)),
            Token::Dimension(n, unit) => {
                text.push_str(&signed(*n, &text));
                text.push_str(unit);
            }
            Token::Delim(c @ ('+' | '-')) => text.push(*c),
            Token::Whitespace => {}
            _ => return None,
        }
    }
    let text = text.to_ascii_lowercase();
    match text.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let Some((a, b)) = text.split_once('n') else {
        return Some((0, text.parse().ok()?));
    };
    let a = match a {
        "" | "+" => 1,
        "-" => -1,
        other => other.parse().ok()?,
    };
    let b = if b.is_empty() { 0 } else { b.parse().ok()? };
    Some((a, b))
}

/// The tokenizer drops a leading `+`, which matters after `n`.
fn signed(n: f32, before: &str) -> String {
    let needs_plus = n >= 0.0 && before.ends_with(['n', 'N']);
    format!("{}{}", if needs_plus { "+" } else { "" }, n as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokenizer::tokenize;

    fn parse(s: &str) -> Option<Vec<Selector>> {
        Selector::parse_list(&tokenize(s))
    }

    #[test]
    fn compounds_and_combinators() {
        let list = parse("div#a.b > ul li + a[href^='x'] ~ p, *").unwrap();
        assert_eq!(list.len(), 2);
        let first = &list[0];
        assert_eq!(first.subject.tag.as_deref(), Some("p"));
        let combinators: Vec<_> = first.context.iter().map(|c| c.0).collect();
        assert_eq!(
            combinators,
            [
                Combinator::LaterSibling,
                Combinator::NextSibling,
                Combinator::Descendant,
                Combinator::Child
            ]
        );
        assert_eq!(first.specificity, (1, 2, 5));
        assert_eq!(list[1].specificity, (0, 0, 0));
    }

    #[test]
    fn pseudo_classes() {
        let nth = |s: &str| match parse(s).unwrap()[0].subject.pseudos[0] {
            PseudoClass::Nth { a, b, .. } => (a, b),
            ref other => panic!("{other:?}"),
        };
        assert_eq!(nth("li:nth-child(2n+1)"), (2, 1));
        assert_eq!(nth("li:nth-child(odd)"), (2, 1));
        assert_eq!(nth("li:nth-child( 3 )"), (0, 3));
        assert_eq!(nth("li:nth-child(-n + 3)"), (-1, 3));
        assert_eq!(nth("li:nth-child(n-2)"), (1, -2));
        assert_eq!(parse("a:not(.x, #y)").unwrap()[0].specificity, (1, 0, 1));
        assert_eq!(parse("a:where(#y)").unwrap()[0].specificity, (0, 0, 1));
        assert_eq!(
            parse("a:is(.x > p, #y b:not(.z))").unwrap()[0].specificity,
            (1, 1, 2)
        );
        assert!(parse(":where(:not(ul > li), :has(a), b)").is_some());
        assert!(parse("a:not(:has(b))").is_none());
        // Design systems set their variables on `:root, :host`.
        assert!(parse(":root, :host, :host(.a) b").is_some());
        assert!(parse(&format!("{}a{}", ":is(".repeat(9999), ")".repeat(9999))).is_some());
        let part = |s: &str| parse(s).unwrap()[0].pseudo_element;
        assert_eq!(part("p::before"), Some(PseudoElement::Before));
        assert_eq!(part("p:after"), Some(PseudoElement::After));
        assert!(parse("p::before").unwrap()[0].subject.pseudos.is_empty());
        assert_eq!(part("::after"), Some(PseudoElement::After));
        // Other parts, and these two in the middle, match nothing.
        assert_eq!(
            parse("p::first-line").unwrap()[0].subject.pseudos,
            [PseudoClass::Never]
        );
        assert_eq!(part("p::before b"), None);
    }

    #[test]
    fn invalid_selectors_reject_the_list() {
        for bad in [
            "",
            "a,",
            "a >",
            "> a",
            "a:unknown",
            "a..b",
            "a, b:-moz-x",
            "a $ b",
        ] {
            assert!(parse(bad).is_none(), "{bad}");
        }
    }
}
