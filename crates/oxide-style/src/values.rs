//! Parsing of individual CSS values from tokens.

use oxide_css::Token;

use crate::colors::named;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    pub const WHITE: Color = Color::rgb(255, 255, 255);
    pub const TRANSPARENT: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
}

/// Pixels plus a percentage of something.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Linear {
    pub px: f32,
    pub percent: f32,
}

impl Linear {
    fn resolve(self, base: f32) -> f32 {
        self.px + base * self.percent / 100.0
    }
}

/// A computed length. Percentages are left for layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    Px(f32),
    Percent(f32),
    /// What is left of `calc()`, `min()`, `max()` or `clamp()` when it mixes
    /// pixels and percentages: a value kept within a floor and a ceiling.
    Calc {
        value: Linear,
        least: Option<Linear>,
        most: Option<Linear>,
    },
}

impl Length {
    pub const ZERO: Length = Length::Px(0.0);

    /// In pixels, with percentages taken of `base`.
    pub fn resolve(self, base: f32) -> f32 {
        match self {
            Length::Px(px) => px,
            Length::Percent(p) => base * p / 100.0,
            Length::Calc { value, least, most } => {
                let mut px = value.resolve(base);
                if let Some(most) = most {
                    px = px.min(most.resolve(base));
                }
                if let Some(least) = least {
                    px = px.max(least.resolve(base));
                }
                px
            }
        }
    }

    /// Whether it cannot be known without the percentage base.
    pub fn has_percent(self) -> bool {
        !matches!(self, Length::Px(_))
    }

    /// In pixels, if there is a base wherever one is needed.
    pub fn resolve_in(self, base: Option<f32>) -> Option<f32> {
        match self {
            Length::Px(px) => Some(px),
            _ => base.map(|base| self.resolve(base)),
        }
    }
}

/// What relative units are measured against.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Units {
    pub em: f32,
    pub rem: f32,
    pub viewport: (f32, f32),
}

/// The value split at top-level whitespace, each part keeping its functions
/// whole.
pub(crate) fn components(tokens: &[Token]) -> Vec<&[Token]> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (i, token) in tokens.iter().enumerate() {
        match token {
            Token::Function(_) | Token::LeftParen => depth += 1,
            Token::RightParen => depth = depth.saturating_sub(1),
            Token::Whitespace if depth == 0 => {
                if i > start {
                    parts.push(&tokens[start..i]);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    if tokens.len() > start {
        parts.push(&tokens[start..]);
    }
    parts
}

pub(crate) fn keyword(part: &[Token]) -> Option<String> {
    match part {
        [Token::Ident(word)] => Some(word.to_ascii_lowercase()),
        _ => None,
    }
}

/// A number with a unit, in pixels.
pub(crate) fn dimension(n: f32, unit: &str, units: Units) -> Option<f32> {
    let (vw, vh) = units.viewport;
    Some(
        n * match unit {
            "px" => 1.0,
            "em" => units.em,
            "rem" => units.rem,
            "ex" | "ch" => units.em * 0.5,
            "vw" => vw / 100.0,
            "vh" => vh / 100.0,
            "vmin" => vw.min(vh) / 100.0,
            "vmax" => vw.max(vh) / 100.0,
            "pt" => 96.0 / 72.0,
            "pc" => 16.0,
            "in" => 96.0,
            "cm" => 96.0 / 2.54,
            "mm" => 96.0 / 25.4,
            "q" => 96.0 / 101.6,
            _ => return None,
        },
    )
}

pub(crate) fn length(part: &[Token], units: Units) -> Option<Length> {
    match part {
        [Token::Percentage(p)] => Some(Length::Percent(*p)),
        [Token::Number(n)] if *n == 0.0 => Some(Length::ZERO),
        [Token::Dimension(n, unit)] => dimension(*n, unit, units).map(Length::Px),
        [Token::Function(_), ..] => crate::calc::evaluate(part, units),
        _ => None,
    }
}

fn hex(text: &str) -> Option<Color> {
    let digits: Vec<u8> = text
        .chars()
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect::<Option<_>>()?;
    let pair = |i: usize| digits[i] * 16 + digits[i + 1];
    Some(match digits.len() {
        3 | 4 => Color {
            r: digits[0] * 17,
            g: digits[1] * 17,
            b: digits[2] * 17,
            a: digits.get(3).map_or(255, |d| d * 17),
        },
        6 | 8 => Color {
            r: pair(0),
            g: pair(2),
            b: pair(4),
            a: if digits.len() == 8 { pair(6) } else { 255 },
        },
        _ => return None,
    })
}

/// `current` is what `currentColor` stands for.
pub(crate) fn color(part: &[Token], current: Color) -> Option<Color> {
    match part {
        [Token::Hash(text)] => hex(text),
        [Token::Ident(word)] => match word.to_ascii_lowercase().as_str() {
            "transparent" => Some(Color::TRANSPARENT),
            "currentcolor" => Some(current),
            other => named(other),
        },
        [Token::Function(name), arguments @ .., Token::RightParen] => {
            function_color(name, arguments)
        }
        _ => None,
    }
}

/// `rgb()`, `rgba()`, `hsl()` and `hsla()`, in comma or space syntax.
fn function_color(name: &str, tokens: &[Token]) -> Option<Color> {
    let arguments: Vec<&Token> = tokens
        .iter()
        .filter(|t| !matches!(t, Token::Whitespace | Token::Comma | Token::Delim('/')))
        .collect();
    if !(3..=4).contains(&arguments.len()) {
        return None;
    }
    let alpha = match arguments.get(3) {
        None => 1.0,
        Some(Token::Number(n)) => *n,
        Some(Token::Percentage(p)) => p / 100.0,
        Some(_) => return None,
    };
    let byte = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    let a = byte(alpha * 255.0);
    match name {
        "rgb" | "rgba" => {
            let channel = |t: &Token| match t {
                Token::Number(n) => Some(byte(*n)),
                Token::Percentage(p) => Some(byte(p * 2.55)),
                _ => None,
            };
            Some(Color {
                r: channel(arguments[0])?,
                g: channel(arguments[1])?,
                b: channel(arguments[2])?,
                a,
            })
        }
        "hsl" | "hsla" => {
            let hue = match arguments[0] {
                Token::Number(n) => *n,
                Token::Dimension(n, unit) if unit == "deg" => *n,
                Token::Dimension(n, unit) if unit == "turn" => n * 360.0,
                _ => return None,
            };
            let fraction = |t: &Token| match t {
                Token::Percentage(p) | Token::Number(p) => Some((p / 100.0).clamp(0.0, 1.0)),
                _ => None,
            };
            let saturation = fraction(arguments[1])?;
            let lightness = fraction(arguments[2])?;
            let channel = |n: f32| {
                let k = (n + hue.rem_euclid(360.0) / 30.0) % 12.0;
                let chroma = saturation * lightness.min(1.0 - lightness);
                byte((lightness - chroma * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * 255.0)
            };
            Some(Color {
                r: channel(0.0),
                g: channel(8.0),
                b: channel(4.0),
                a,
            })
        }
        _ => None,
    }
}
