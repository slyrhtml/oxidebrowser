//! Background images and where they go.
//!
//! `url()` images and gradients are drawn. A layer holding any other kind of
//! image keeps its place in the list and paints nothing.

use std::sync::Arc;

use oxide_css::Token;

use crate::{
    gradient::{self, Gradient},
    values::{Color, Length, Linear, Units, color, components, keyword, length},
};

/// Most layers kept of one list.
const MAX_LAYERS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BackgroundSize {
    /// As small as covers the whole box.
    Cover,
    /// As large as fits inside the box.
    Contain,
    /// Width and height; `None` is `auto`.
    Fixed([Option<Length>; 2]),
}

/// The lists behind the `background-*` properties. The number of layers is the
/// number of images, and the other lists repeat as often as needed.
#[derive(Debug, Clone, PartialEq)]
pub struct Background {
    images: Vec<Option<BackgroundImage>>,
    positions: Vec<[Length; 2]>,
    sizes: Vec<BackgroundSize>,
    /// Whether to tile across and down.
    repeats: Vec<[bool; 2]>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BackgroundImage {
    /// As written, so possibly relative to the document.
    Url(Arc<str>),
    Gradient(Arc<Gradient>),
}

/// One image and how to place it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackgroundLayer<'a> {
    pub image: &'a BackgroundImage,
    pub position: [Length; 2],
    pub size: BackgroundSize,
    pub repeat: [bool; 2],
}

impl Default for Background {
    fn default() -> Self {
        Self {
            images: vec![None],
            positions: vec![[Length::Percent(0.0); 2]],
            sizes: vec![BackgroundSize::Fixed([None; 2])],
            repeats: vec![[true; 2]],
        }
    }
}

impl Background {
    /// The layers with an image, from the one on top to the one underneath.
    pub fn layers(&self) -> impl DoubleEndedIterator<Item = BackgroundLayer<'_>> {
        self.images.iter().enumerate().filter_map(|(i, image)| {
            Some(BackgroundLayer {
                image: image.as_ref()?,
                position: self.positions[i % self.positions.len()],
                size: self.sizes[i % self.sizes.len()],
                repeat: self.repeats[i % self.repeats.len()],
            })
        })
    }
}

pub(crate) fn copy(name: &str, from: &Background, to: &mut Background) {
    match name {
        "background-image" => to.images.clone_from(&from.images),
        "background-position" => to.positions.clone_from(&from.positions),
        "background-size" => to.sizes.clone_from(&from.sizes),
        "background-repeat" => to.repeats.clone_from(&from.repeats),
        _ => {}
    }
}

/// The comma-separated parts of a value.
pub(crate) fn list(value: &[Token]) -> Vec<&[Token]> {
    let mut items = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (i, token) in value.iter().enumerate() {
        match token {
            Token::Function(_) | Token::LeftParen => depth += 1,
            Token::RightParen => depth = depth.saturating_sub(1),
            Token::Comma if depth == 0 => {
                items.push(&value[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    items.push(&value[start..]);
    items
}

/// The address in `url(...)`, quoted or not.
fn address(part: &[Token]) -> Option<&str> {
    match part {
        [Token::Url(url)] => Some(url),
        [Token::Function(name), rest @ ..] if name == "url" => rest.iter().find_map(|t| match t {
            Token::String(url) => Some(url.as_str()),
            _ => None,
        }),
        _ => None,
    }
}

/// An image, or `None` for `none` and for kinds that are not drawn. A gradient
/// that cannot be read makes the value invalid.
fn image(part: &[Token], units: Units, current: Color) -> Option<Option<BackgroundImage>> {
    if let Some(url) = address(part) {
        let url = Some(url.trim()).filter(|u| !u.is_empty());
        return Some(url.map(|u| BackgroundImage::Url(u.into())));
    }
    match part {
        [Token::Function(name), arguments @ .., Token::RightParen]
            if gradient::is_supported(name) =>
        {
            let gradient = gradient::parse(name, arguments, units, current)?;
            Some(Some(BackgroundImage::Gradient(Arc::new(gradient))))
        }
        [Token::Function(_), ..] => Some(None),
        _ => (keyword(part).as_deref() == Some("none")).then_some(None),
    }
}

/// `left`, `top` and so on: which axis it names, if only one, and how far along.
pub(crate) fn side(part: &[Token]) -> Option<(Option<usize>, f32)> {
    Some(match keyword(part)?.as_str() {
        "left" => (Some(0), 0.0),
        "right" => (Some(0), 100.0),
        "top" => (Some(1), 0.0),
        "bottom" => (Some(1), 100.0),
        "center" => (None, 50.0),
        _ => return None,
    })
}

/// An offset measured back from the far side.
fn from_end(offset: Length) -> Option<Length> {
    let value = match offset {
        Length::Px(px) => Linear {
            px: -px,
            percent: 100.0,
        },
        Length::Percent(p) => return Some(Length::Percent(100.0 - p)),
        Length::Calc { .. } => return None,
    };
    Some(Length::Calc {
        value,
        least: None,
        most: None,
    })
}

pub(crate) fn position(parts: &[&[Token]], units: Units) -> Option<[Length; 2]> {
    let center = Length::Percent(50.0);
    let along = |percent: f32| Length::Percent(percent);
    match *parts {
        [one] => Some(match side(one) {
            Some((Some(1), p)) => [center, along(p)],
            Some((_, p)) => [along(p), center],
            None => [length(one, units)?, center],
        }),
        [first, second] => {
            let (a, b) = (side(first), side(second));
            // Keywords may be given in either order.
            let swapped = matches!(a, Some((Some(1), _))) || matches!(b, Some((Some(0), _)));
            let (first, second, a, b) = if swapped {
                (second, first, b, a)
            } else {
                (first, second, a, b)
            };
            let axis = |part, side: Option<(Option<usize>, f32)>, want: usize| match side {
                Some((named, p)) => named.is_none_or(|n| n == want).then_some(along(p)),
                None => length(part, units),
            };
            Some([axis(first, a, 0)?, axis(second, b, 1)?])
        }
        // Sides, each optionally followed by how far in from it.
        _ if parts.len() <= 4 => {
            let mut at = [None; 2];
            let mut centers = 0;
            let mut rest = parts;
            while let [word, tail @ ..] = rest {
                let (axis, percent) = side(word)?;
                rest = tail;
                let Some(axis) = axis else {
                    centers += 1;
                    continue;
                };
                let offset = rest.first().and_then(|&p| length(p, units));
                if offset.is_some() {
                    rest = &rest[1..];
                }
                at[axis] = Some(match offset {
                    Some(offset) if percent > 0.0 => from_end(offset)?,
                    Some(offset) => offset,
                    None => along(percent),
                });
            }
            let missing = at.iter().filter(|a| a.is_none()).count();
            (centers <= missing).then(|| at.map(|a| a.unwrap_or(center)))
        }
        _ => None,
    }
}

fn size(parts: &[&[Token]], units: Units) -> Option<BackgroundSize> {
    let dimension = |part: &[Token]| match keyword(part).as_deref() {
        Some("auto") => Some(None),
        _ => length(part, units)
            .filter(|l| !matches!(l, Length::Px(v) | Length::Percent(v) if *v < 0.0))
            .map(Some),
    };
    Some(match *parts {
        [one] => match keyword(one).as_deref() {
            Some("cover") => BackgroundSize::Cover,
            Some("contain") => BackgroundSize::Contain,
            _ => BackgroundSize::Fixed([dimension(one)?, None]),
        },
        [width, height] => BackgroundSize::Fixed([dimension(width)?, dimension(height)?]),
        _ => return None,
    })
}

fn repeat(parts: &[&[Token]]) -> Option<[bool; 2]> {
    // `space` and `round` are tiled like `repeat`.
    let one = |part: &[Token]| match keyword(part)?.as_str() {
        "repeat" | "space" | "round" => Some(true),
        "no-repeat" => Some(false),
        _ => None,
    };
    Some(match *parts {
        [word] => match keyword(word)?.as_str() {
            "repeat-x" => [true, false],
            "repeat-y" => [false, true],
            _ => [one(word)?; 2],
        },
        [across, down] => [one(across)?, one(down)?],
        _ => return None,
    })
}

/// Sets one list. `None`, changing nothing, if any item of it is not understood.
pub(crate) fn set(
    background: &mut Background,
    name: &str,
    value: &[Token],
    units: Units,
    current: Color,
) -> Option<()> {
    let items = list(value).into_iter().take(MAX_LAYERS);
    match name {
        "background-image" => {
            background.images = items
                .map(|item| match components(item)[..] {
                    [part] => image(part, units, current),
                    _ => None,
                })
                .collect::<Option<_>>()?;
        }
        "background-position" => {
            background.positions = items
                .map(|item| position(&components(item), units))
                .collect::<Option<_>>()?;
        }
        "background-size" => {
            background.sizes = items
                .map(|item| size(&components(item), units))
                .collect::<Option<_>>()?;
        }
        "background-repeat" => {
            background.repeats = items
                .map(|item| repeat(&components(item)))
                .collect::<Option<_>>()?;
        }
        _ => return None,
    }
    Some(())
}

/// The words of one layer of the `background` shorthand, with `/` made a part
/// of its own.
fn words(layer: &[Token]) -> Vec<&[Token]> {
    let mut words = Vec::new();
    for part in components(layer) {
        let mut depth = 0usize;
        let mut start = 0;
        for (i, token) in part.iter().enumerate() {
            match token {
                Token::Function(_) | Token::LeftParen => depth += 1,
                Token::RightParen => depth = depth.saturating_sub(1),
                Token::Delim('/') if depth == 0 => {
                    words.push(&part[start..i]);
                    words.push(&part[i..=i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        words.push(&part[start..]);
    }
    words.retain(|w| !w.is_empty());
    words
}

fn is_position_word(part: &[Token]) -> bool {
    side(part).is_some()
        || matches!(part, [Token::Percentage(_) | Token::Dimension(..)])
        || matches!(part, [Token::Number(n)] if *n == 0.0)
        || matches!(part, [Token::Function(name), ..] if matches!(name.as_str(), "calc" | "min" | "max" | "clamp"))
}

fn is_size_word(part: &[Token]) -> bool {
    matches!(keyword(part).as_deref(), Some("auto" | "cover" | "contain"))
        || (side(part).is_none() && is_position_word(part))
}

/// Splits `background` into the color and the four lists, so that each can be
/// read like a property of its own.
pub(crate) fn shorthand(value: &[Token]) -> Vec<(String, Vec<Token>)> {
    let ident = |word: &str| vec![Token::Ident(word.to_owned())];
    let mut background_color = ident("transparent");
    let [mut images, mut positions, mut sizes, mut repeats] = <[Vec<Token>; 4]>::default();
    for (index, layer) in list(value).into_iter().take(MAX_LAYERS).enumerate() {
        let words = words(layer);
        let mut image_part = ident("none");
        let mut position_part = Vec::new();
        let mut size_part = Vec::new();
        let mut repeat_part = Vec::new();
        let mut i = 0;
        let space = |out: &mut Vec<Token>, part: &[Token]| {
            if !out.is_empty() {
                out.push(Token::Whitespace);
            }
            out.extend_from_slice(part);
        };
        while i < words.len() {
            let part = words[i];
            i += 1;
            let word = keyword(part);
            match word.as_deref() {
                Some("repeat" | "repeat-x" | "repeat-y" | "no-repeat" | "space" | "round") => {
                    space(&mut repeat_part, part);
                }
                // Where the image is measured from and scrolls with: ignored.
                Some("scroll" | "fixed" | "local") => {}
                Some("border-box" | "padding-box" | "content-box") => {}
                _ if part == [Token::Delim('/')] => {
                    while i < words.len() && is_size_word(words[i]) {
                        space(&mut size_part, words[i]);
                        i += 1;
                    }
                }
                _ if is_position_word(part) => space(&mut position_part, part),
                _ if color(part, crate::Color::BLACK).is_some() => {
                    background_color = part.to_vec();
                }
                _ => image_part = part.to_vec(),
            }
        }
        let layer = |out: &mut Vec<Token>, part: Vec<Token>, default: &[Token]| {
            if index > 0 {
                out.push(Token::Comma);
            }
            if part.is_empty() {
                out.extend_from_slice(default);
            } else {
                out.extend(part);
            }
        };
        layer(&mut images, image_part, &[]);
        layer(
            &mut positions,
            position_part,
            &[
                Token::Percentage(0.0),
                Token::Whitespace,
                Token::Percentage(0.0),
            ],
        );
        layer(&mut sizes, size_part, &ident("auto"));
        layer(&mut repeats, repeat_part, &ident("repeat"));
    }
    [
        ("background-color", background_color),
        ("background-image", images),
        ("background-position", positions),
        ("background-size", sizes),
        ("background-repeat", repeats),
    ]
    .map(|(name, value)| (name.to_owned(), value))
    .into()
}
