//! Media queries: media types and the common size and preference features.

use crate::{
    condition::{self, Condition},
    container::ContainerSize,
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
    /// False if the media type is not one this screen is.
    screen: bool,
    condition: Option<Condition<Feature>>,
}

/// A length in a query, whose `em` and `rem` are not known until it is asked.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Amount {
    px: f32,
    em: f32,
    rem: f32,
}

impl Amount {
    fn pixels(self, em: f32, rem: f32) -> f32 {
        self.px + self.em * em + self.rem * rem
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Feature {
    /// The viewport's width, or its height, against a length.
    Size {
        height: bool,
        compare: Compare,
        length: Amount,
    },
    Portrait(bool),
    Dark(bool),
    ReducedMotion(bool),
    /// Something that never changes for this browser.
    Fixed(bool),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Compare {
    Less,
    AtMost,
    Equal,
    AtLeast,
    More,
}

impl Compare {
    fn holds(self, size: f32, length: f32) -> bool {
        match self {
            Compare::Less => size < length,
            Compare::AtMost => size <= length,
            Compare::Equal => size == length,
            Compare::AtLeast => size >= length,
            Compare::More => size > length,
        }
    }

    /// The same comparison with its sides swapped.
    fn flipped(self) -> Self {
        match self {
            Compare::Less => Compare::More,
            Compare::AtMost => Compare::AtLeast,
            Compare::Equal => Compare::Equal,
            Compare::AtLeast => Compare::AtMost,
            Compare::More => Compare::Less,
        }
    }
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
        let answer = if !self.screen {
            Some(false)
        } else {
            match &self.condition {
                None => Some(true),
                Some(condition) => condition.evaluate(&|f| f.holds(context)),
            }
        };
        // What is not understood does not match, negated or not.
        answer.is_some_and(|a| a != self.negated)
    }
}

impl Feature {
    fn holds(self, context: &MediaContext) -> bool {
        match self {
            Feature::Size {
                height,
                compare,
                length,
            } => {
                let size = if height {
                    context.height
                } else {
                    context.width
                };
                // In a media query, both are the initial font size.
                compare.holds(size, length.pixels(16.0, 16.0))
            }
            Feature::Portrait(p) => (context.height >= context.width) == p,
            Feature::Dark(d) => context.dark == d,
            Feature::ReducedMotion(r) => context.reduced_motion == r,
            Feature::Fixed(value) => value,
        }
    }

    /// The answer about a container, for the features that are about size.
    pub(crate) fn holds_of(&self, container: &ContainerSize) -> bool {
        match *self {
            Feature::Size {
                height,
                compare,
                length,
            } => {
                let size = if height {
                    container.height
                } else {
                    container.width
                };
                let length = length.pixels(container.font_size, container.root_font_size);
                compare.holds(size, length)
            }
            Feature::Portrait(p) => (container.height >= container.width) == p,
            _ => false,
        }
    }
}

fn query(tokens: &[Token]) -> Query {
    let word = |tokens: &[Token]| match tokens.first() {
        Some(Token::Ident(w)) => Some(w.to_ascii_lowercase()),
        _ => None,
    };
    let mut rest = trim(tokens);
    let mut negated = false;
    // `not` and `only` before a media type belong to the query. Before a
    // bracket, `not` belongs to the condition.
    if let Some(modifier @ ("not" | "only")) = word(rest).as_deref()
        && word(trim(&rest[1..])).is_some()
    {
        negated = modifier == "not";
        rest = trim(&rest[1..]);
    }
    let Some(media) = word(rest).filter(|w| w != "not") else {
        return Query {
            negated,
            screen: true,
            condition: Some(condition::parse(rest, &leaf)),
        };
    };
    rest = trim(&rest[1..]);
    let condition = (!rest.is_empty()).then(|| match word(rest).as_deref() {
        Some("and") => condition::parse(&rest[1..], &leaf),
        _ => Condition::Unknown,
    });
    Query {
        negated,
        screen: matches!(media.as_str(), "screen" | "all"),
        condition,
    }
}

/// A feature as it is written between brackets.
pub(crate) fn leaf(function: Option<&str>, tokens: &[Token]) -> Condition<Feature> {
    if function.is_some() {
        return Condition::Unknown;
    }
    let tokens: Vec<Token> = tokens
        .iter()
        .filter(|t| **t != Token::Whitespace)
        .cloned()
        .collect();
    match tokens.as_slice() {
        [Token::Ident(name), Token::Colon, value @ ..] => named(&name.to_ascii_lowercase(), value),
        // On its own, a feature asks whether there is any of it.
        [Token::Ident(name)] => match name.to_ascii_lowercase().as_str() {
            "width" | "height" | "hover" | "any-hover" | "pointer" | "any-pointer" | "color" => {
                Condition::Test(Feature::Fixed(true))
            }
            _ => Condition::Unknown,
        },
        _ => range(&tokens),
    }
}

fn named(name: &str, value: &[Token]) -> Condition<Feature> {
    let size = |height, compare| {
        length(value).map_or(Condition::Unknown, |length| {
            Condition::Test(Feature::Size {
                height,
                compare,
                length,
            })
        })
    };
    let word = match value {
        [Token::Ident(w)] => w.to_ascii_lowercase(),
        _ => String::new(),
    };
    let feature = match (name, word.as_str()) {
        ("min-width", _) => return size(false, Compare::AtLeast),
        ("max-width", _) => return size(false, Compare::AtMost),
        ("width", _) => return size(false, Compare::Equal),
        ("min-height", _) => return size(true, Compare::AtLeast),
        ("max-height", _) => return size(true, Compare::AtMost),
        ("height", _) => return size(true, Compare::Equal),
        ("orientation", "portrait") => Feature::Portrait(true),
        ("orientation", "landscape") => Feature::Portrait(false),
        ("prefers-color-scheme", "dark") => Feature::Dark(true),
        ("prefers-color-scheme", "light") => Feature::Dark(false),
        ("prefers-reduced-motion", "reduce") => Feature::ReducedMotion(true),
        ("prefers-reduced-motion", "no-preference") => Feature::ReducedMotion(false),
        // A screen with a mouse, in its usual colors.
        ("hover" | "any-hover", "hover") => Feature::Fixed(true),
        ("hover" | "any-hover", "none") => Feature::Fixed(false),
        ("pointer" | "any-pointer", "fine") => Feature::Fixed(true),
        ("pointer" | "any-pointer", "coarse" | "none") => Feature::Fixed(false),
        ("forced-colors", "none") => Feature::Fixed(true),
        ("forced-colors", "active") => Feature::Fixed(false),
        ("prefers-contrast" | "prefers-reduced-transparency", "no-preference") => {
            Feature::Fixed(true)
        }
        ("prefers-contrast", "more" | "less" | "custom") => Feature::Fixed(false),
        ("prefers-reduced-transparency", "reduce") => Feature::Fixed(false),
        _ => return Condition::Unknown,
    };
    Condition::Test(feature)
}

/// `width >= 600px`, and `400px < width <= 700px`.
fn range(tokens: &[Token]) -> Condition<Feature> {
    let mut sides = vec![Vec::new()];
    let mut compares = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let Token::Delim(sign @ ('<' | '>' | '=')) = tokens[i] else {
            if let Some(side) = sides.last_mut() {
                side.push(tokens[i].clone());
            }
            i += 1;
            continue;
        };
        let equals = sign != '=' && tokens.get(i + 1) == Some(&Token::Delim('='));
        compares.push(match (sign, equals) {
            ('<', false) => Compare::Less,
            ('<', true) => Compare::AtMost,
            ('>', false) => Compare::More,
            ('>', true) => Compare::AtLeast,
            _ => Compare::Equal,
        });
        sides.push(Vec::new());
        i += if equals { 2 } else { 1 };
    }
    let axis = |side: &[Token]| match side {
        [Token::Ident(name)] if name.eq_ignore_ascii_case("width") => Some(false),
        [Token::Ident(name)] if name.eq_ignore_ascii_case("height") => Some(true),
        _ => None,
    };
    let test = |height, compare, side: &[Token]| {
        length(side).map_or(Condition::Unknown, |length| {
            Condition::Test(Feature::Size {
                height,
                compare,
                length,
            })
        })
    };
    match (sides.as_slice(), compares.as_slice()) {
        ([left, right], &[compare]) => match (axis(left), axis(right)) {
            (Some(height), None) => test(height, compare, right),
            (None, Some(height)) => test(height, compare.flipped(), left),
            _ => Condition::Unknown,
        },
        ([low, middle, high], &[first, second]) => match axis(middle) {
            Some(height) => Condition::All(vec![
                test(height, first.flipped(), low),
                test(height, second, high),
            ]),
            None => Condition::Unknown,
        },
        _ => Condition::Unknown,
    }
}

/// A length, or a `calc()` that adds and subtracts them.
fn length(tokens: &[Token]) -> Option<Amount> {
    let amount = |token: &Token| {
        let mut out = Amount::default();
        match token {
            Token::Dimension(n, unit) => match unit.as_str() {
                "px" => out.px = *n,
                "em" => out.em = *n,
                "rem" => out.rem = *n,
                _ => return None,
            },
            _ => return None,
        }
        Some(out)
    };
    match tokens {
        [Token::Number(n)] if *n == 0.0 => Some(Amount::default()),
        [Token::Function(name), sum @ .., Token::RightParen]
            if name.eq_ignore_ascii_case("calc") =>
        {
            let (mut total, mut sign) = (Amount::default(), 1.0);
            for token in sum {
                match token {
                    Token::Delim('+') => {}
                    Token::Delim('-') => sign = -1.0,
                    _ => {
                        let next = amount(token)?;
                        total.px += sign * next.px;
                        total.em += sign * next.em;
                        total.rem += sign * next.rem;
                        sign = 1.0;
                    }
                }
            }
            Some(total)
        }
        [token] => amount(token),
        _ => None,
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
            "(width >= 800px)",
            "(width<=800px)",
            "screen and (800px <= width)",
            "(400px < width <= 50rem)",
            "(width <= calc(50rem + .02px))",
            "(min-width: 100px) and (max-width: 900px)",
            "(max-width: 10px) or (min-width: 100px)",
            "not (width < 800px)",
            "((width > 1px) and (not (width > 800px)))",
            "(hover: hover) and (pointer: fine)",
        ] {
            assert!(matches(yes), "{yes}");
        }
        for no in [
            "print",
            "(min-width: 900px)",
            "not screen",
            "(width > 800px)",
            "(width < calc(50rem - .02px))",
            "(400px < width < 800px)",
            "not (hover: hover)",
            "(pointer: coarse)",
            "(nonsense)",
            "not (nonsense)",
            "screen and (nonsense: 1)",
            "(width > 1px) and (width > 1px) or (width > 1px)",
        ] {
            assert!(!matches(no), "{no}");
        }
    }
}
