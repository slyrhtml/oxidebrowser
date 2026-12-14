//! The `not`, `and` and `or` of `@media` and `@supports` conditions.

use crate::{parser::block_len, selector::trim, tokenizer::Token};

/// Deepest a condition may nest.
const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub enum Condition<T> {
    Test(T),
    Not(Box<Condition<T>>),
    All(Vec<Condition<T>>),
    Any(Vec<Condition<T>>),
    /// Not understood. It stays unknown when negated, so neither a test nor
    /// its opposite passes.
    Unknown,
}

impl<T> Condition<T> {
    /// Whether any test in the condition is one `wanted` picks out.
    pub(crate) fn any(&self, wanted: &dyn Fn(&T) -> bool) -> bool {
        match self {
            Condition::Test(t) => wanted(t),
            Condition::Not(inner) => inner.any(wanted),
            Condition::All(list) | Condition::Any(list) => list.iter().any(|c| c.any(wanted)),
            Condition::Unknown => false,
        }
    }

    /// `None` if the answer depends on something not understood.
    pub fn evaluate(&self, test: &dyn Fn(&T) -> bool) -> Option<bool> {
        match self {
            Condition::Test(t) => Some(test(t)),
            Condition::Not(inner) => inner.evaluate(test).map(|v| !v),
            Condition::All(list) => combine(list, test, false),
            Condition::Any(list) => combine(list, test, true),
            Condition::Unknown => None,
        }
    }
}

/// `decisive` settles the answer whatever else is unknown: `true` for "or",
/// `false` for "and".
fn combine<T>(list: &[Condition<T>], test: &dyn Fn(&T) -> bool, decisive: bool) -> Option<bool> {
    let mut answer = Some(!decisive);
    for condition in list {
        match condition.evaluate(test) {
            Some(value) if value == decisive => return Some(decisive),
            Some(_) => {}
            None => answer = None,
        }
    }
    answer
}

/// Reads one test: what is inside a pair of brackets, or the arguments of the
/// function named.
pub(crate) type Leaf<'a, T> = dyn Fn(Option<&str>, &[Token]) -> Condition<T> + 'a;

pub(crate) fn parse<T>(tokens: &[Token], leaf: &Leaf<'_, T>) -> Condition<T> {
    nested(tokens, leaf, 0)
}

fn nested<T>(tokens: &[Token], leaf: &Leaf<'_, T>, depth: usize) -> Condition<T> {
    if depth > MAX_DEPTH {
        return Condition::Unknown;
    }
    let word = |token: &Token, word: &str| matches!(token, Token::Ident(w) if w.eq_ignore_ascii_case(word));
    let mut rest = trim(tokens);
    let negated = rest.first().is_some_and(|t| word(t, "not"));
    if negated {
        rest = trim(&rest[1..]);
    }
    let mut groups = Vec::new();
    let mut any = None;
    loop {
        let Some(first) = rest.first() else {
            return Condition::Unknown;
        };
        let len = block_len(rest);
        let contents = &rest[1..len];
        let contents = trim(
            contents
                .strip_suffix(&[Token::RightParen])
                .unwrap_or(contents),
        );
        groups.push(match first {
            Token::LeftParen => {
                let grouped = contents
                    .first()
                    .is_some_and(|t| *t == Token::LeftParen || word(t, "not"));
                if grouped {
                    nested(contents, leaf, depth + 1)
                } else {
                    leaf(None, contents)
                }
            }
            Token::Function(name) => leaf(Some(name), contents),
            _ => return Condition::Unknown,
        });
        rest = trim(&rest[len..]);
        let Some(joiner) = rest.first() else {
            break;
        };
        let or = word(joiner, "or");
        // One list is all "and" or all "or".
        if !(or || word(joiner, "and")) || any.is_some_and(|a| a != or) {
            return Condition::Unknown;
        }
        any = Some(or);
        rest = trim(&rest[1..]);
    }
    let joined = match (groups.len(), any) {
        (1, _) => groups.pop().unwrap_or(Condition::Unknown),
        (_, Some(true)) => Condition::Any(groups),
        _ => Condition::All(groups),
    };
    if negated {
        Condition::Not(Box::new(joined))
    } else {
        joined
    }
}
