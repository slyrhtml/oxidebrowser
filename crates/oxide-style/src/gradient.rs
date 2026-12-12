//! `linear-gradient()`, `radial-gradient()` and their repeating forms. Conic
//! gradients are not supported.

use oxide_css::Token;

use crate::{
    background::{list, position, side},
    values::{Color, Length, Units, color, components, keyword, length},
};

/// Most color stops and hints kept of one gradient.
const MAX_STOPS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Direction {
    /// Clockwise from straight up, in radians.
    Angle(f32),
    /// Toward a side or a corner: each of -1, 0 and 1, across and down.
    Toward(f32, f32),
}

/// Where a radial gradient reaches its end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Extent {
    ClosestSide,
    FarthestSide,
    ClosestCorner,
    FarthestCorner,
    /// Radii across and down.
    Given([Length; 2]),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GradientShape {
    Linear(Direction),
    Radial {
        circle: bool,
        extent: Extent,
        center: [Length; 2],
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stop {
    /// A color, and how far along it is if said.
    Color(Color, Option<Length>),
    /// Where the colors on either side are mixed half and half.
    Hint(Length),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    pub shape: GradientShape,
    pub repeating: bool,
    /// At least two colors, and no two hints together.
    pub stops: Vec<Stop>,
}

fn plain_name(name: &str) -> &str {
    let name = name.strip_prefix("-webkit-").unwrap_or(name);
    name.strip_prefix("repeating-").unwrap_or(name)
}

pub(crate) fn is_supported(name: &str) -> bool {
    matches!(plain_name(name), "linear-gradient" | "radial-gradient")
}

/// An angle in radians.
fn angle(part: &[Token]) -> Option<f32> {
    match part {
        [Token::Number(n)] if *n == 0.0 => Some(0.0),
        [Token::Dimension(n, unit)] => Some(match unit.as_str() {
            "deg" => n.to_radians(),
            "grad" => (n * 0.9).to_radians(),
            "rad" => *n,
            "turn" => n * std::f32::consts::TAU,
            _ => return None,
        }),
        _ => None,
    }
}

/// `to top right` and the like. The old prefixed syntax leaves out `to` and
/// names the side the gradient starts from.
fn toward(words: &[&[Token]], prefixed: bool) -> Option<Direction> {
    let words = match words.split_first() {
        Some((first, rest)) if keyword(first).as_deref() == Some("to") && !prefixed => rest,
        _ if prefixed => words,
        _ => return None,
    };
    let mut to = [None; 2];
    for word in words {
        let (axis, percent) = side(word)?;
        let slot = &mut to[axis?];
        if slot.is_some() {
            return None;
        }
        *slot = Some(percent / 50.0 - 1.0);
    }
    let sign = if prefixed { -1.0 } else { 1.0 };
    let [x, y] = to.map(|v| v.map_or(0.0, |v| v * sign));
    (!words.is_empty()).then_some(Direction::Toward(x, y))
}

fn linear(words: &[&[Token]], prefixed: bool) -> Option<GradientShape> {
    let direction = match words {
        [one] if angle(one).is_some() => {
            let angle = angle(one)?;
            // The old syntax measured from the right, anticlockwise.
            Direction::Angle(if prefixed {
                std::f32::consts::FRAC_PI_2 - angle
            } else {
                angle
            })
        }
        _ => toward(words, prefixed)?,
    };
    Some(GradientShape::Linear(direction))
}

/// The shape, size and center of a radial gradient.
fn radial(words: &[&[Token]], units: Units) -> Option<GradientShape> {
    let at = words
        .iter()
        .position(|w| keyword(w).as_deref() == Some("at"));
    let center = match at {
        Some(at) => position(&words[at + 1..], units)?,
        None => [Length::Percent(50.0); 2],
    };
    let mut circle = None;
    let mut extent = None;
    let mut radii = Vec::new();
    for word in &words[..at.unwrap_or(words.len())] {
        match keyword(word).as_deref() {
            Some("circle") => circle = Some(true),
            Some("ellipse") => circle = Some(false),
            Some("closest-side" | "contain") => extent = Some(Extent::ClosestSide),
            Some("farthest-side") => extent = Some(Extent::FarthestSide),
            Some("closest-corner") => extent = Some(Extent::ClosestCorner),
            Some("farthest-corner" | "cover") => extent = Some(Extent::FarthestCorner),
            _ => radii.push(
                length(word, units)
                    .filter(|l| !matches!(l, Length::Px(v) | Length::Percent(v) if *v < 0.0))?,
            ),
        }
    }
    let extent = match (&radii[..], extent) {
        ([], extent) => extent.unwrap_or(Extent::FarthestCorner),
        ([radius], None) => {
            circle = circle.or(Some(true));
            Extent::Given([*radius; 2])
        }
        (&[x, y], None) => Extent::Given([x, y]),
        _ => return None,
    };
    Some(GradientShape::Radial {
        circle: circle.unwrap_or(false),
        extent,
        center,
    })
}

/// One argument of the list: a color with up to two places, or a hint.
fn stops(words: &[&[Token]], units: Units, current: Color, out: &mut Vec<Stop>) -> Option<()> {
    let at = |part: &[Token]| length(part, units);
    match *words {
        [one] => out.push(match color(one, current) {
            Some(color) => Stop::Color(color, None),
            None => Stop::Hint(at(one)?),
        }),
        [first, place] => {
            out.push(Stop::Color(color(first, current)?, Some(at(place)?)));
        }
        [first, from, to] => {
            let color = color(first, current)?;
            out.push(Stop::Color(color, Some(at(from)?)));
            out.push(Stop::Color(color, Some(at(to)?)));
        }
        _ => return None,
    }
    Some(())
}

/// Reads what is between the parentheses.
pub(crate) fn parse(
    name: &str,
    arguments: &[Token],
    units: Units,
    current: Color,
) -> Option<Gradient> {
    let radial_one = plain_name(name) == "radial-gradient";
    let prefixed = name.starts_with("-webkit-");
    let mut arguments = list(arguments).into_iter().map(components).peekable();
    // The first argument describes the shape unless it is a color stop.
    let described = arguments
        .peek()
        .is_some_and(|words| words.first().is_some_and(|w| color(w, current).is_none()));
    let shape = match arguments.next_if(|_| described) {
        Some(words) if radial_one => radial(&words, units)?,
        Some(words) => linear(&words, prefixed)?,
        None if radial_one => radial(&[], units)?,
        // Downward.
        None => GradientShape::Linear(Direction::Toward(0.0, 1.0)),
    };
    let mut found = Vec::new();
    for words in arguments {
        stops(&words, units, current, &mut found)?;
        if found.len() > MAX_STOPS {
            return None;
        }
    }
    let colors = found
        .iter()
        .filter(|s| matches!(s, Stop::Color(..)))
        .count();
    let hint = |s: &Stop| matches!(s, Stop::Hint(_));
    let misplaced = found.first().is_some_and(hint)
        || found.last().is_some_and(hint)
        || found.windows(2).any(|pair| pair.iter().all(hint));
    (colors >= 2 && !misplaced).then_some(Gradient {
        shape,
        repeating: name.contains("repeating-"),
        stops: found,
    })
}
