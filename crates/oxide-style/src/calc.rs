//! `calc()`, `min()`, `max()` and `clamp()` on lengths.
//!
//! Everything but the percentage base is known when styles are computed, so an
//! expression comes down to pixels plus a percentage, with an optional floor
//! and ceiling of the same form. That covers how these are usually written.
//! An expression that does not reduce to it, such as the sum of two `min()`s of
//! percentages, is invalid here.

use oxide_css::Token;

use crate::values::{Length, Linear, Units, dimension};

/// Deepest nesting of parentheses and functions.
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, Copy)]
struct Bounded {
    value: Linear,
    least: Option<Linear>,
    most: Option<Linear>,
}

#[derive(Debug, Clone, Copy)]
enum Term {
    Number(f32),
    Length(Bounded),
}

impl Linear {
    fn plus(self, other: Linear) -> Linear {
        Linear {
            px: self.px + other.px,
            percent: self.percent + other.percent,
        }
    }

    fn times(self, factor: f32) -> Linear {
        Linear {
            px: self.px * factor,
            percent: self.percent * factor,
        }
    }

    /// Which of two is smaller, if that does not depend on the percentage base.
    fn at_most(self, other: Linear) -> Option<bool> {
        if self.percent == other.percent {
            Some(self.px <= other.px)
        } else if self.px == other.px {
            // A base is never negative.
            Some(self.percent <= other.percent)
        } else {
            None
        }
    }
}

impl Bounded {
    fn exact(value: Linear) -> Self {
        Self {
            value,
            least: None,
            most: None,
        }
    }

    fn is_exact(&self) -> bool {
        self.least.is_none() && self.most.is_none()
    }

    fn plus(self, other: Bounded) -> Option<Bounded> {
        let (bounded, offset) = if other.is_exact() {
            (self, other.value)
        } else if self.is_exact() {
            (other, self.value)
        } else {
            return None;
        };
        Some(Bounded {
            value: bounded.value.plus(offset),
            least: bounded.least.map(|l| l.plus(offset)),
            most: bounded.most.map(|m| m.plus(offset)),
        })
    }

    fn times(self, factor: f32) -> Bounded {
        let scale = |l: Option<Linear>| l.map(|l| l.times(factor));
        // A negative factor turns the floor into the ceiling.
        let (least, most) = if factor < 0.0 {
            (self.most, self.least)
        } else {
            (self.least, self.most)
        };
        Bounded {
            value: self.value.times(factor),
            least: scale(least),
            most: scale(most),
        }
    }

    /// `min()` of the two if `smaller`, and `max()` if not.
    fn pick(self, other: Bounded, smaller: bool) -> Option<Bounded> {
        let (mut kept, other) = if other.is_exact() {
            (self, other.value)
        } else if self.is_exact() {
            (other, self.value)
        } else {
            return None;
        };
        let better = |a: Linear, b: Linear| {
            let a_first = a.at_most(b)? == smaller;
            Some(if a_first { a } else { b })
        };
        let (limit, opposite) = if smaller {
            (&mut kept.most, kept.least)
        } else {
            (&mut kept.least, kept.most)
        };
        if opposite.is_some() {
            return None;
        }
        match *limit {
            None => match better(kept.value, other) {
                Some(value) => kept.value = value,
                None => *limit = Some(other),
            },
            Some(current) => match better(current, other) {
                Some(value) => *limit = Some(value),
                None => kept.value = better(kept.value, other)?,
            },
        }
        Some(kept)
    }
}

struct Parser<'a> {
    tokens: Vec<&'a Token>,
    at: usize,
    units: Units,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn next(&mut self) -> Option<&'a Token> {
        let token = self.tokens.get(self.at).copied();
        self.at += 1;
        token
    }

    fn take(&mut self, wanted: &Token) -> bool {
        let found = self.tokens.get(self.at).copied() == Some(wanted);
        self.at += usize::from(found);
        found
    }

    fn sum(&mut self) -> Option<Term> {
        let mut total = self.product()?;
        loop {
            let sign = if self.take(&Token::Delim('+')) {
                1.0
            } else if self.take(&Token::Delim('-')) {
                -1.0
            } else {
                return Some(total);
            };
            total = match (total, self.product()?) {
                (Term::Number(a), Term::Number(b)) => Term::Number(a + sign * b),
                (Term::Length(a), Term::Length(b)) => Term::Length(a.plus(b.times(sign))?),
                _ => return None,
            };
        }
    }

    fn product(&mut self) -> Option<Term> {
        let mut total = self.atom()?;
        loop {
            let divide = if self.take(&Token::Delim('*')) {
                false
            } else if self.take(&Token::Delim('/')) {
                true
            } else {
                return Some(total);
            };
            total = match (total, self.atom()?) {
                (_, Term::Number(0.0)) if divide => return None,
                (Term::Number(a), Term::Number(b)) => {
                    Term::Number(if divide { a / b } else { a * b })
                }
                (Term::Length(a), Term::Number(b)) => {
                    Term::Length(a.times(if divide { 1.0 / b } else { b }))
                }
                (Term::Number(a), Term::Length(b)) if !divide => Term::Length(b.times(a)),
                _ => return None,
            };
        }
    }

    fn atom(&mut self) -> Option<Term> {
        let exact = |px, percent| Term::Length(Bounded::exact(Linear { px, percent }));
        Some(match self.next()? {
            Token::Number(n) => Term::Number(*n),
            Token::Percentage(p) => exact(0.0, *p),
            Token::Dimension(n, unit) => exact(dimension(*n, unit, self.units)?, 0.0),
            Token::LeftParen => self.group("calc")?,
            Token::Function(name) => self.group(&name.to_ascii_lowercase())?,
            _ => return None,
        })
    }

    /// The arguments of a function, up to and including its `)`.
    fn group(&mut self, name: &str) -> Option<Term> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        let mut arguments = vec![self.sum()?];
        while self.take(&Token::Comma) {
            arguments.push(self.sum()?);
        }
        if !self.take(&Token::RightParen) {
            return None;
        }
        self.depth -= 1;
        let lengths = || {
            arguments
                .iter()
                .map(|term| match term {
                    Term::Length(length) => Some(*length),
                    Term::Number(_) => None,
                })
                .collect::<Option<Vec<_>>>()
        };
        match (name, arguments.len()) {
            ("calc" | "-webkit-calc", 1) => Some(arguments[0]),
            ("min" | "max", _) => {
                let all = lengths()?;
                let smaller = name == "min";
                let mut kept = all[0];
                for &other in &all[1..] {
                    kept = kept.pick(other, smaller)?;
                }
                Some(Term::Length(kept))
            }
            ("clamp", 3) => {
                let all = lengths()?;
                all.iter().all(Bounded::is_exact).then(|| {
                    Term::Length(Bounded {
                        value: all[1].value,
                        least: Some(all[0].value),
                        most: Some(all[2].value),
                    })
                })
            }
            _ => None,
        }
    }
}

/// The length a function such as `calc()` stands for.
pub(crate) fn evaluate(part: &[Token], units: Units) -> Option<Length> {
    let mut parser = Parser {
        tokens: part
            .iter()
            .filter(|t| !matches!(t, Token::Whitespace))
            .collect(),
        at: 0,
        units,
        depth: 0,
    };
    let Term::Length(found) = parser.atom()? else {
        return None;
    };
    if parser.at != parser.tokens.len() {
        return None;
    }
    let parts = [Some(found.value), found.least, found.most];
    let mut parts = parts.into_iter().flatten();
    if !parts
        .clone()
        .all(|l| l.px.is_finite() && l.percent.is_finite())
    {
        return None;
    }
    let length = Length::Calc {
        value: found.value,
        least: found.least,
        most: found.most,
    };
    Some(if parts.all(|l| l.percent == 0.0) {
        Length::Px(length.resolve(0.0))
    } else if found.is_exact() && found.value.px == 0.0 {
        Length::Percent(found.value.percent)
    } else {
        length
    })
}
