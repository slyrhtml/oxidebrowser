//! `transform`, `translate` and `scale`.
//!
//! Only where a box ends up and whether it can be seen are kept: turning,
//! skewing and resizing what is drawn are not supported.

use std::sync::Arc;

use oxide_css::Token;

use crate::values::{Length, Units, components, keyword, length};

/// The most functions one `transform` may hold.
const MAX_STEPS: usize = 32;

/// Offsets past this are of no use, and would overflow sums made with them.
const FAR: f32 = 1.0e7;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// Percentages are of the box's own width and height.
    Translate(Length, Length),
    /// The linear part of `matrix(a, b, c, d, …)`.
    Linear([f32; 4]),
}

/// The transform properties of a box.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Transform {
    /// The `translate` property, which applies first.
    translate: Option<(Length, Length)>,
    /// The `scale` property, which applies next.
    scale: Option<(f32, f32)>,
    steps: Option<Arc<[Step]>>,
}

impl Transform {
    fn all(&self) -> impl Iterator<Item = Step> + '_ {
        let translate = self.translate.map(|(x, y)| Step::Translate(x, y));
        let scale = self.scale.map(|(x, y)| Step::Linear([x, 0.0, 0.0, y]));
        translate
            .into_iter()
            .chain(scale)
            .chain(self.steps.iter().flat_map(|s| s.iter().copied()))
    }

    /// How far the middle of a box of this size moves.
    pub fn offset(&self, width: f32, height: f32) -> (f32, f32) {
        let ([mut a, mut b, mut c, mut d], mut x, mut y) = ([1.0, 0.0, 0.0, 1.0], 0.0, 0.0);
        for step in self.all() {
            match step {
                Step::Translate(across, down) => {
                    let (across, down) = (across.resolve(width), down.resolve(height));
                    x += a * across + c * down;
                    y += b * across + d * down;
                }
                Step::Linear([e, f, g, h]) => {
                    (a, b, c, d) = (a * e + c * f, b * e + d * f, a * g + c * h, b * g + d * h);
                }
            }
        }
        let bounded = |v: f32| {
            if v.is_finite() {
                v.clamp(-FAR, FAR)
            } else {
                0.0
            }
        };
        (bounded(x), bounded(y))
    }

    /// Whether the box is scaled to nothing, so that none of it shows.
    pub fn collapses(&self) -> bool {
        self.all().any(|step| match step {
            Step::Linear([a, b, c, d]) => (a * d - b * c).abs() < 1.0e-6,
            Step::Translate(..) => false,
        })
    }

    /// Sets one of the three properties. `None` if the value cannot be read.
    pub(crate) fn set(&mut self, name: &str, value: &[Token], units: Units) -> Option<()> {
        let none = keyword(value).as_deref() == Some("none");
        match name {
            "translate" => {
                self.translate = if none {
                    None
                } else {
                    let parts = components(value);
                    // A third value moves towards the viewer.
                    let [x, rest @ ..] = parts.as_slice() else {
                        return None;
                    };
                    let y = match rest.first() {
                        Some(y) => length(y, units)?,
                        None => Length::ZERO,
                    };
                    (rest.len() <= 2).then_some(())?;
                    Some((length(x, units)?, y))
                };
            }
            "scale" => {
                self.scale = if none {
                    None
                } else {
                    let factors: Vec<f32> = components(value)
                        .into_iter()
                        .map(factor)
                        .collect::<Option<_>>()?;
                    match factors[..] {
                        [both] => Some((both, both)),
                        [x, y] | [x, y, _] => Some((x, y)),
                        _ => return None,
                    }
                };
            }
            _ => {
                self.steps = if none {
                    None
                } else {
                    Some(functions(value, units)?.into())
                };
            }
        }
        Some(())
    }

    pub(crate) fn copy(&mut self, name: &str, from: &Self) {
        match name {
            "translate" => self.translate = from.translate,
            "scale" => self.scale = from.scale,
            _ => self.steps.clone_from(&from.steps),
        }
    }

    pub(crate) fn is_none(&self) -> bool {
        *self == Self::default()
    }
}

fn factor(part: &[Token]) -> Option<f32> {
    match part {
        [Token::Number(n)] => Some(*n),
        [Token::Percentage(p)] => Some(p / 100.0),
        _ => None,
    }
}

fn radians(part: &[Token]) -> Option<f32> {
    match part {
        [Token::Number(n)] if *n == 0.0 => Some(0.0),
        [Token::Dimension(n, unit)] => Some(match unit.to_ascii_lowercase().as_str() {
            "deg" => n.to_radians(),
            "rad" => *n,
            "grad" => (n * 0.9).to_radians(),
            "turn" => (n * 360.0).to_radians(),
            _ => return None,
        }),
        _ => None,
    }
}

/// The arguments of the function `tokens` begins with, and what follows it.
fn arguments(tokens: &[Token]) -> Option<(Vec<&[Token]>, &[Token])> {
    let (mut depth, mut start, mut parts) = (0usize, 0, Vec::new());
    for (i, token) in tokens.iter().enumerate() {
        match token {
            Token::Function(_) | Token::LeftParen => depth += 1,
            Token::RightParen if depth == 0 => {
                parts.push(trim(&tokens[start..i]));
                return Some((parts, &tokens[i + 1..]));
            }
            Token::RightParen => depth -= 1,
            Token::Comma if depth == 0 => {
                parts.push(trim(&tokens[start..i]));
                start = i + 1;
            }
            _ => {}
        }
    }
    None
}

fn trim(mut tokens: &[Token]) -> &[Token] {
    while let [Token::Whitespace, rest @ ..] = tokens {
        tokens = rest;
    }
    while let [rest @ .., Token::Whitespace] = tokens {
        tokens = rest;
    }
    tokens
}

fn functions(value: &[Token], units: Units) -> Option<Vec<Step>> {
    let mut steps = Vec::new();
    let mut rest = trim(value);
    while !rest.is_empty() {
        let [Token::Function(name), inside @ ..] = rest else {
            return None;
        };
        let (arguments, after) = arguments(inside)?;
        rest = trim(after);
        let at = |i: usize| arguments.get(i).copied();
        let count = arguments.len();
        let distance = |i: usize| length(at(i)?, units);
        let number = |i: usize| factor(at(i)?);
        let step = match (name.to_ascii_lowercase().as_str(), count) {
            ("translate", 1) | ("translatex", 1) => Step::Translate(distance(0)?, Length::ZERO),
            ("translatey", 1) => Step::Translate(Length::ZERO, distance(0)?),
            ("translate", 2) | ("translate3d", 3) => Step::Translate(distance(0)?, distance(1)?),
            ("scale", 1) => Step::Linear([number(0)?, 0.0, 0.0, number(0)?]),
            ("scale", 2) | ("scale3d", 3) => Step::Linear([number(0)?, 0.0, 0.0, number(1)?]),
            ("scalex", 1) => Step::Linear([number(0)?, 0.0, 0.0, 1.0]),
            ("scaley", 1) => Step::Linear([1.0, 0.0, 0.0, number(0)?]),
            ("rotate" | "rotatez", 1) => {
                let (sin, cos) = radians(at(0)?)?.sin_cos();
                Step::Linear([cos, sin, -sin, cos])
            }
            ("matrix", 6) => {
                if steps.len() < MAX_STEPS {
                    steps.push(Step::Translate(
                        Length::Px(number(4)?),
                        Length::Px(number(5)?),
                    ));
                }
                Step::Linear([number(0)?, number(1)?, number(2)?, number(3)?])
            }
            // Depth and slant change nothing that is drawn here.
            ("skew" | "skewx" | "skewy" | "translatez" | "scalez" | "perspective", _)
            | ("rotatex" | "rotatey" | "rotate3d" | "matrix3d", _) => continue,
            _ => return None,
        };
        if steps.len() == MAX_STEPS {
            return None;
        }
        steps.push(step);
    }
    Some(steps)
}
