//! The properties that paint SVG shapes.
//!
//! These are kept as an element sets them, not inherited: a shape brought in by
//! `<use>` takes what it does not set from the `<use>`, not from where it was
//! written, so whoever draws the tree passes them down.

use std::sync::Arc;

use oxide_css::Token;
use oxide_dom::Element;

use crate::values::{Color, components, keyword};

/// The most lengths a dash pattern may hold.
const MAX_DASHES: usize = 32;

/// The presentation attributes this module understands.
pub(crate) const ATTRIBUTES: [&str; 14] = [
    "fill",
    "fill-rule",
    "fill-opacity",
    "stroke",
    "stroke-width",
    "stroke-opacity",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stop-color",
    "stop-opacity",
    "opacity",
];

#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    None,
    Color(Color),
    /// `currentColor`
    Current,
    /// A gradient named by id, with what to use if there is none.
    Reference(Arc<str>, Option<Color>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// What one element sets. Lengths are in the shape's own units.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SvgStyle {
    pub fill: Option<Paint>,
    pub even_odd: Option<bool>,
    pub fill_opacity: Option<f32>,
    pub stroke: Option<Paint>,
    pub stroke_width: Option<f32>,
    pub stroke_opacity: Option<f32>,
    pub line_cap: Option<LineCap>,
    pub line_join: Option<LineJoin>,
    pub miter_limit: Option<f32>,
    /// Empty for a solid line.
    pub dashes: Option<Arc<[f32]>>,
    pub dash_offset: Option<f32>,
    pub stop_color: Option<Paint>,
    pub stop_opacity: Option<f32>,
    pub opacity: Option<f32>,
}

pub(crate) fn is_svg(name: &str) -> bool {
    // `opacity` also applies to HTML, and is handled there.
    name != "opacity" && ATTRIBUTES.contains(&name)
}

impl SvgStyle {
    /// What an element's attributes alone say, for one no style was computed
    /// for.
    pub fn from_attributes(element: &Element) -> Self {
        let mut style = Self::default();
        for attribute in &element.attributes {
            let name = attribute.name.as_str();
            if ATTRIBUTES.contains(&name) {
                style.set(name, &oxide_css::tokenize(attribute.value.trim()));
            }
        }
        style
    }

    /// Applies one property. A value that cannot be read changes nothing.
    pub(crate) fn set(&mut self, name: &str, value: &[Token]) {
        // Leaving a property unset is what inherits it.
        if let Some("inherit" | "unset" | "revert") = keyword(value).as_deref() {
            return self.clear(name);
        }
        match name {
            "fill" => set(&mut self.fill, paint(value)),
            "stroke" => set(&mut self.stroke, paint(value)),
            "stop-color" => set(&mut self.stop_color, paint(value)),
            "fill-rule" => set(
                &mut self.even_odd,
                match keyword(value).as_deref() {
                    Some("evenodd") => Some(true),
                    Some("nonzero") => Some(false),
                    _ => None,
                },
            ),
            "fill-opacity" => set(&mut self.fill_opacity, fraction(value)),
            "stroke-opacity" => set(&mut self.stroke_opacity, fraction(value)),
            "stop-opacity" => set(&mut self.stop_opacity, fraction(value)),
            "opacity" => set(&mut self.opacity, fraction(value)),
            "stroke-width" => set(&mut self.stroke_width, size(value).filter(|w| *w >= 0.0)),
            "stroke-dashoffset" => set(&mut self.dash_offset, size(value)),
            "stroke-miterlimit" => set(&mut self.miter_limit, size(value).filter(|m| *m >= 1.0)),
            "stroke-linecap" => set(
                &mut self.line_cap,
                match keyword(value).as_deref() {
                    Some("butt") => Some(LineCap::Butt),
                    Some("round") => Some(LineCap::Round),
                    Some("square") => Some(LineCap::Square),
                    _ => None,
                },
            ),
            "stroke-linejoin" => set(
                &mut self.line_join,
                match keyword(value).as_deref() {
                    Some("miter") => Some(LineJoin::Miter),
                    Some("round") => Some(LineJoin::Round),
                    Some("bevel") => Some(LineJoin::Bevel),
                    _ => None,
                },
            ),
            "stroke-dasharray" => set(&mut self.dashes, dashes(value)),
            _ => {}
        }
    }

    pub(crate) fn clear(&mut self, name: &str) {
        match name {
            "fill" => self.fill = None,
            "fill-rule" => self.even_odd = None,
            "fill-opacity" => self.fill_opacity = None,
            "stroke" => self.stroke = None,
            "stroke-width" => self.stroke_width = None,
            "stroke-opacity" => self.stroke_opacity = None,
            "stroke-linecap" => self.line_cap = None,
            "stroke-linejoin" => self.line_join = None,
            "stroke-miterlimit" => self.miter_limit = None,
            "stroke-dasharray" => self.dashes = None,
            "stroke-dashoffset" => self.dash_offset = None,
            "stop-color" => self.stop_color = None,
            "stop-opacity" => self.stop_opacity = None,
            "opacity" => self.opacity = None,
            _ => {}
        }
    }
}

fn set<T>(slot: &mut Option<T>, value: Option<T>) {
    if value.is_some() {
        *slot = value;
    }
}

fn color(part: &[Token]) -> Option<Paint> {
    if keyword(part).as_deref() == Some("currentcolor") {
        return Some(Paint::Current);
    }
    crate::values::color(part, Color::BLACK).map(Paint::Color)
}

fn paint(value: &[Token]) -> Option<Paint> {
    let parts = components(value);
    let first = *parts.first()?;
    let address = match first {
        [Token::Url(address)] => Some(address),
        [
            Token::Function(name),
            Token::String(address),
            Token::RightParen,
        ] if name.eq_ignore_ascii_case("url") => Some(address),
        _ => None,
    };
    if let Some(address) = address {
        let id = address.strip_prefix('#')?;
        let fallback = match parts.get(1).and_then(|p| color(p)) {
            Some(Paint::Color(color)) => Some(color),
            _ => None,
        };
        return Some(Paint::Reference(id.into(), fallback));
    }
    match keyword(first).as_deref() {
        Some("none") => Some(Paint::None),
        _ => color(first),
    }
}

/// A number, or a length in pixels. Attributes may leave the unit off.
fn size(value: &[Token]) -> Option<f32> {
    match components(value).as_slice() {
        [[Token::Number(n)]] => Some(*n),
        [[Token::Dimension(n, unit)]] if unit.eq_ignore_ascii_case("px") => Some(*n),
        _ => None,
    }
}

fn fraction(value: &[Token]) -> Option<f32> {
    match components(value).as_slice() {
        [[Token::Number(n)]] => Some(n.clamp(0.0, 1.0)),
        [[Token::Percentage(p)]] => Some((p / 100.0).clamp(0.0, 1.0)),
        _ => None,
    }
}

fn dashes(value: &[Token]) -> Option<Arc<[f32]>> {
    if keyword(value).as_deref() == Some("none") {
        return Some(Arc::default());
    }
    let mut lengths = Vec::new();
    for token in value {
        match token {
            Token::Number(n) if *n >= 0.0 => lengths.push(*n),
            Token::Dimension(n, unit) if *n >= 0.0 && unit == "px" => lengths.push(*n),
            Token::Comma | Token::Whitespace => {}
            _ => return None,
        }
        if lengths.len() > MAX_DASHES {
            return None;
        }
    }
    // An odd pattern is run twice, so that dashes and gaps take turns.
    if lengths.len() % 2 == 1 {
        lengths.extend_from_within(..);
    }
    Some(lengths.into())
}
