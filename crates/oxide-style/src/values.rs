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

/// A resolved length: pixels, or a percentage left for layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    Px(f32),
    Percent(f32),
}

impl Length {
    pub const ZERO: Length = Length::Px(0.0);

    pub fn resolve(self, base: f32) -> f32 {
        match self {
            Length::Px(px) => px,
            Length::Percent(p) => base * p / 100.0,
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

pub(crate) fn length(part: &[Token], units: Units) -> Option<Length> {
    let px = match part {
        [Token::Percentage(p)] => return Some(Length::Percent(*p)),
        [Token::Number(n)] if *n == 0.0 => 0.0,
        [Token::Dimension(n, unit)] => {
            let (vw, vh) = units.viewport;
            n * match unit.as_str() {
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
            }
        }
        _ => return None,
    };
    Some(Length::Px(px))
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
