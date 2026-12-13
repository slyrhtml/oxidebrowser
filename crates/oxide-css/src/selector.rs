//! Selector parsing. Matching lives in `oxide-style`.

use std::{iter, slice, sync::Arc};

use crate::tokenizer::Token;

/// (ids, classes and attributes and pseudo-classes, types)
pub type Specificity = (u32, u32, u32);

/// Longest selector accepted, in compound parts.
const MAX_PARTS: usize = 32;
/// Deepest `:is()`, `:where()` and `:not()` may nest. Each level can multiply
/// the work of matching by the depth of the document.
const MAX_NESTING: usize = 3;
/// Most parts `&` may stand for, or a nested selector may come to, counting
/// every simple selector inside it. Nesting repeats selectors inside one
/// another, so without a bound a short sheet could ask for endless matching.
const MAX_WEIGHT: usize = 256;
/// Largest parent copied into a nested selector rather than referred to.
const MAX_COPIED: usize = 32;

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
    Not(Arc<[Selector]>),
    /// `:is()`, `:where()`, and an `&` that could not be written out.
    Any(Arc<[Selector]>),
    Has(Arc<[Relative]>),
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

/// One argument of `:has()`, such as `> img`.
#[derive(Debug, Clone, PartialEq)]
pub struct Relative {
    /// How the outermost part of the selector sits to the element that has it.
    pub combinator: Combinator,
    pub selector: Selector,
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
            .map(|part| Selector::parse(part, 0, &mut Nesting::default()))
            .collect()
    }

    /// Parses the selectors of a rule nested in one that selects `parent`.
    /// `None` also if nesting them would pass the limits on size.
    pub(crate) fn parse_nested_list(
        tokens: &[Token],
        parent: &Arc<[Selector]>,
    ) -> Option<Vec<Selector>> {
        if !fits(parent, MAX_WEIGHT) {
            return None;
        }
        split_commas(tokens)
            .into_iter()
            .map(|part| Selector::nested(part, parent))
            .collect()
    }

    fn nested(tokens: &[Token], parent: &Arc<[Selector]>) -> Option<Selector> {
        let tokens = trim(tokens);
        // `> a` is relative to the parent, as is `a` with no `&` in it.
        let leading = tokens.first().and_then(combinator);
        let tokens = &tokens[usize::from(leading.is_some())..];
        let mut nesting = Nesting {
            parent: Some(parent),
            ..Nesting::default()
        };
        let mut selector = Selector::parse(tokens, 0, &mut nesting)?;
        if leading.is_some() || !nesting.written {
            let anchor = Compound {
                pseudos: vec![PseudoClass::Any(parent.clone())],
                ..Compound::default()
            };
            selector
                .context
                .push((leading.unwrap_or(Combinator::Descendant), anchor));
            add(&mut selector.specificity, highest(parent));
        }
        selector.write_out(parent);
        (selector.context.len() < MAX_PARTS
            && fits(slice::from_ref(&selector), MAX_WEIGHT)
            && selector.levels() <= MAX_NESTING)
            .then_some(selector)
    }

    /// Copies a lone parent into the places `&` stands for it, where that
    /// means the same and saves matching it apart.
    fn write_out(&mut self, parent: &Arc<[Selector]>) {
        let [only] = &**parent else {
            return;
        };
        if !fits(parent, MAX_COPIED) {
            return;
        }
        // A parent of one compound can go anywhere. One that says something
        // of ancestors or siblings only where nothing is further out.
        if only.context.is_empty() {
            merge(&mut self.subject, parent, &only.subject);
            for (_, compound) in &mut self.context {
                merge(compound, parent, &only.subject);
            }
        } else if self.context.len() + only.context.len() < MAX_PARTS {
            let outermost = match self.context.last_mut() {
                Some((_, compound)) => compound,
                None => &mut self.subject,
            };
            if merge(outermost, parent, &only.subject) {
                self.context.extend(only.context.iter().cloned());
            }
        }
    }

    fn compounds(&self) -> impl Iterator<Item = &Compound> {
        iter::once(&self.subject).chain(self.context.iter().map(|c| &c.1))
    }

    /// How many selector lists deep matching this goes.
    fn levels(&self) -> usize {
        self.compounds()
            .flat_map(|c| &c.pseudos)
            .filter_map(|p| p.arguments().map(|s| 1 + s.levels()).max())
            .max()
            .unwrap_or(0)
    }

    /// `depth` counts the pseudo-classes this selector is an argument of.
    fn parse(tokens: &[Token], depth: usize, nesting: &mut Nesting) -> Option<Selector> {
        let tokens = trim(tokens);
        let mut pos = 0;
        let mut specificity = (0, 0, 0);
        let mut parts = vec![compound(
            tokens,
            &mut pos,
            &mut specificity,
            depth,
            nesting,
        )?];
        let mut combinators = Vec::new();
        while pos < tokens.len() {
            let mut combinator = None;
            while let Some(token) = tokens.get(pos) {
                match token {
                    Token::Whitespace => {
                        combinator.get_or_insert(Combinator::Descendant);
                    }
                    token => match self::combinator(token) {
                        Some(written)
                            if matches!(combinator, None | Some(Combinator::Descendant)) =>
                        {
                            combinator = Some(written);
                        }
                        _ => break,
                    },
                }
                pos += 1;
            }
            combinators.push(combinator?);
            parts.push(compound(
                tokens,
                &mut pos,
                &mut specificity,
                depth,
                nesting,
            )?);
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

/// What `&` stands for while a selector is read.
#[derive(Default)]
struct Nesting<'a> {
    /// The selectors of the rule around this one.
    parent: Option<&'a Arc<[Selector]>>,
    /// Whether an `&` has been seen.
    written: bool,
    /// Whether this is inside `:has()`, which may not hold another.
    in_has: bool,
}

impl PseudoClass {
    /// The selectors this one asks about.
    fn arguments(&self) -> impl Iterator<Item = &Selector> {
        let (plain, relative): (&[Selector], &[Relative]) = match self {
            PseudoClass::Any(list) | PseudoClass::Not(list) => (list, &[]),
            PseudoClass::Has(list) => (&[], list),
            _ => (&[], &[]),
        };
        plain.iter().chain(relative.iter().map(|r| &r.selector))
    }
}

fn has_has(selector: &Selector) -> bool {
    selector
        .compounds()
        .flat_map(|c| &c.pseudos)
        .any(|p| matches!(p, PseudoClass::Has(_)) || p.arguments().any(has_has))
}

fn relative(tokens: &[Token], depth: usize, nesting: &mut Nesting) -> Option<Relative> {
    let tokens = trim(tokens);
    let leading = tokens.first().and_then(combinator);
    let tokens = &tokens[usize::from(leading.is_some())..];
    let selector =
        Selector::parse(tokens, depth, nesting).filter(|s| s.pseudo_element.is_none())?;
    Some(Relative {
        combinator: leading.unwrap_or(Combinator::Descendant),
        selector,
    })
}

fn combinator(token: &Token) -> Option<Combinator> {
    match token {
        Token::Delim('>') => Some(Combinator::Child),
        Token::Delim('+') => Some(Combinator::NextSibling),
        Token::Delim('~') => Some(Combinator::LaterSibling),
        _ => None,
    }
}

/// The specificity of the most specific of a list.
fn highest(list: &[Selector]) -> Specificity {
    list.iter().map(|s| s.specificity).max().unwrap_or_default()
}

fn add(to: &mut Specificity, more: Specificity) {
    to.0 = to.0.saturating_add(more.0);
    to.1 = to.1.saturating_add(more.1);
    to.2 = to.2.saturating_add(more.2);
}

/// Whether the selectors have at most `limit` parts between them. Stops
/// counting as soon as they do not.
fn fits(list: &[Selector], mut limit: usize) -> bool {
    fn spend(selector: &Selector, left: &mut usize) -> bool {
        selector.compounds().all(|c| {
            let own = 1 + c.ids.len() + c.classes.len() + c.attributes.len() + c.pseudos.len();
            let Some(rest) = left.checked_sub(own) else {
                return false;
            };
            *left = rest;
            let mut arguments = c.pseudos.iter().flat_map(PseudoClass::arguments);
            arguments.all(|s| spend(s, left))
        })
    }
    list.iter().all(|s| spend(s, &mut limit))
}

/// Replaces the `&` in a compound with the parts of the one selector it stands
/// for. `false` if there is none, or the two name different elements.
fn merge(into: &mut Compound, parent: &Arc<[Selector]>, from: &Compound) -> bool {
    let Some(at) = into
        .pseudos
        .iter()
        .position(|p| matches!(p, PseudoClass::Any(list) if Arc::ptr_eq(list, parent)))
    else {
        return false;
    };
    if into.tag.is_some() && from.tag.is_some() && into.tag != from.tag {
        return false;
    }
    into.pseudos.remove(at);
    into.tag = into.tag.take().or_else(|| from.tag.clone());
    into.ids.extend_from_slice(&from.ids);
    into.classes.extend_from_slice(&from.classes);
    into.attributes.extend_from_slice(&from.attributes);
    into.pseudos.extend_from_slice(&from.pseudos);
    true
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
    nesting: &mut Nesting,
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
                out.pseudos.push(pseudo(tokens, pos, spec, depth, nesting)?);
            }
            Some(Token::Delim('&')) => {
                *pos += 1;
                nesting.written = true;
                out.pseudos.push(match nesting.parent {
                    Some(parent) if nesting.in_has && parent.iter().any(has_has) => {
                        return None;
                    }
                    Some(parent) => {
                        add(spec, highest(parent));
                        PseudoClass::Any(parent.clone())
                    }
                    // With no rule around it, `&` is the root and counts
                    // for nothing.
                    None => PseudoClass::Root,
                });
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
    nesting: &mut Nesting,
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
                        Selector::parse(part, depth + 1, nesting)
                            .filter(|s| s.pseudo_element.is_none())
                    };
                    let parts = split_commas(inner).into_iter();
                    // `:is()` and `:where()` pass over what they do not
                    // understand. `:not()` cannot.
                    let list: Arc<[Selector]> = if name == "not" {
                        parts.map(parse).collect::<Option<Vec<_>>>()?.into()
                    } else {
                        parts.filter_map(parse).collect::<Vec<_>>().into()
                    };
                    if name != "where" {
                        add(spec, highest(&list));
                    }
                    Some(if name == "not" {
                        PseudoClass::Not(list)
                    } else {
                        PseudoClass::Any(list)
                    })
                }
                "has" if depth < MAX_NESTING && !nesting.in_has => {
                    nesting.in_has = true;
                    let list = split_commas(inner)
                        .into_iter()
                        .map(|part| relative(part, depth + 1, nesting))
                        .collect::<Option<Vec<_>>>();
                    nesting.in_has = false;
                    let list: Arc<[Relative]> = list?.into();
                    let best = list.iter().map(|r| r.selector.specificity).max();
                    add(spec, best.unwrap_or_default());
                    Some(PseudoClass::Has(list))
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
        assert!(parse("a:not(:has(b)):has(> c, + d e)").is_some());
        assert_eq!(parse("a:has(.x, > #y)").unwrap()[0].specificity, (1, 0, 1));
        for bad in ["a:has()", "a:has(>)", "a:has(:has(b))", "a:has(b::before)"] {
            assert!(parse(bad).is_none(), "{bad}");
        }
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
