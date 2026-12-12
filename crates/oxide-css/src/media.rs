//! Media queries: media types and the common size and preference features.

use crate::{
    selector::{split_commas, trim},
    tokenizer::Token,
};

/// What queries are evaluated against.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MediaContext {
    /// Viewport size in CSS pixels.
    pub width: f32,
    pub height: f32,
    pub dark: bool,
    pub reduced_motion: bool,
}

impl Default for MediaContext {
    fn default() -> Self {
        Self {
            width: 1024.0,
            height: 768.0,
            dark: false,
            reduced_motion: false,
        }
    }
}

/// A comma-separated media query list. It matches if any query does; an empty
/// list always matches.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaList(Vec<Query>);

#[derive(Debug, Clone, PartialEq)]
struct Query {
    negated: bool,
    /// False if the media type or a feature is not one this screen can have.
    screen: bool,
    features: Vec<Feature>,
}

#[derive(Debug, Clone, PartialEq)]
enum Feature {
    MinWidth(f32),
    MaxWidth(f32),
    MinHeight(f32),
    MaxHeight(f32),
    Portrait(bool),
    Dark(bool),
    ReducedMotion(bool),
    Unknown,
}

impl MediaList {
    pub fn parse(tokens: &[Token]) -> Self {
        let tokens = trim(tokens);
        if tokens.is_empty() {
            return Self::default();
        }
        Self(split_commas(tokens).into_iter().map(query).collect())
    }

    pub fn matches(&self, context: &MediaContext) -> bool {
        self.0.is_empty() || self.0.iter().any(|q| q.matches(context))
    }
}

impl Query {
    fn matches(&self, context: &MediaContext) -> bool {
        // An unrecognised feature makes the query false even when negated.
        if self.features.contains(&Feature::Unknown) {
            return false;
        }
        let all = self.screen
            && self.features.iter().all(|f| match *f {
                Feature::MinWidth(w) => context.width >= w,
                Feature::MaxWidth(w) => context.width <= w,
                Feature::MinHeight(h) => context.height >= h,
                Feature::MaxHeight(h) => context.height <= h,
                Feature::Portrait(p) => (context.height >= context.width) == p,
                Feature::Dark(d) => context.dark == d,
                Feature::ReducedMotion(r) => context.reduced_motion == r,
                Feature::Unknown => false,
            });
        all != self.negated
    }
}

fn query(tokens: &[Token]) -> Query {
    let mut out = Query {
        negated: false,
        screen: true,
        features: Vec::new(),
    };
    let mut rest = trim(tokens);
    while let Some((token, tail)) = rest.split_first() {
        rest = tail;
        match token {
            Token::Whitespace => {}
            Token::Ident(word) => match word.to_ascii_lowercase().as_str() {
                "not" => out.negated = true,
                "only" | "and" | "screen" | "all" => {}
                _ => out.screen = false,
            },
            Token::LeftParen => {
                let end = rest
                    .iter()
                    .position(|t| *t == Token::RightParen)
                    .unwrap_or(rest.len());
                out.features.push(feature(&rest[..end]));
                rest = &rest[(end + 1).min(rest.len())..];
            }
            _ => out.features.push(Feature::Unknown),
        }
    }
    out
}

fn feature(tokens: &[Token]) -> Feature {
    let tokens: Vec<&Token> = tokens.iter().filter(|t| **t != Token::Whitespace).collect();
    let [Token::Ident(name), Token::Colon, value] = tokens.as_slice() else {
        return Feature::Unknown;
    };
    let length = match value {
        Token::Dimension(n, unit) if unit == "px" => Some(*n),
        Token::Dimension(n, unit) if unit == "em" || unit == "rem" => Some(n * 16.0),
        Token::Number(n) if *n == 0.0 => Some(0.0),
        _ => None,
    };
    let word = match value {
        Token::Ident(w) => w.to_ascii_lowercase(),
        _ => String::new(),
    };
    match (name.to_ascii_lowercase().as_str(), length, word.as_str()) {
        ("min-width", Some(n), _) => Feature::MinWidth(n),
        ("max-width", Some(n), _) => Feature::MaxWidth(n),
        ("min-height", Some(n), _) => Feature::MinHeight(n),
        ("max-height", Some(n), _) => Feature::MaxHeight(n),
        ("orientation", _, "portrait") => Feature::Portrait(true),
        ("orientation", _, "landscape") => Feature::Portrait(false),
        ("prefers-color-scheme", _, "dark") => Feature::Dark(true),
        ("prefers-color-scheme", _, "light") => Feature::Dark(false),
        ("prefers-reduced-motion", _, "reduce") => Feature::ReducedMotion(true),
        ("prefers-reduced-motion", _, "no-preference") => Feature::ReducedMotion(false),
        _ => Feature::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokenizer::tokenize;

    #[test]
    fn evaluation() {
        let context = MediaContext {
            width: 800.0,
            ..MediaContext::default()
        };
        let matches = |s: &str| MediaList::parse(&tokenize(s)).matches(&context);
        for yes in [
            "",
            "screen",
            "only screen and (min-width: 600px)",
            "print, (max-width: 50em)",
            "not print",
            "(prefers-color-scheme: light)",
        ] {
            assert!(matches(yes), "{yes}");
        }
        for no in [
            "print",
            "(min-width: 900px)",
            "not screen",
            "(hover: hover)",
            "not (hover: hover)",
            "(width >= 1px)",
        ] {
            assert!(!matches(no), "{no}");
        }
    }
}
