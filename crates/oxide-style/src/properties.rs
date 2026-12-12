//! Applying declarations: shorthands expand to longhands, and each longhand
//! writes one field of [`ComputedStyle`].

use oxide_css::Token;

use crate::{
    computed::*,
    values::{Color, Length, Units, color, components, keyword, length},
};

/// Which of the four sides a shorthand's 1–4 values go to.
const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];

fn four<'a>(parts: &[&'a [Token]]) -> Option<[&'a [Token]; 4]> {
    Some(match *parts {
        [a] => [a, a, a, a],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => return None,
    })
}

fn is_style_word(word: &str) -> bool {
    matches!(
        word,
        "none"
            | "hidden"
            | "solid"
            | "dashed"
            | "dotted"
            | "double"
            | "groove"
            | "ridge"
            | "inset"
            | "outset"
    )
}

/// Splits a `border`-like value into width, style and color parts.
fn border_parts(parts: &[&[Token]]) -> [Vec<Token>; 3] {
    let ident = |w: &str| vec![Token::Ident(w.to_owned())];
    // Omitted parts reset to their initial values.
    let mut out = [ident("medium"), ident("none"), ident("currentcolor")];
    for part in parts {
        let word = keyword(part);
        let slot = match (word.as_deref(), *part) {
            (Some(w), _) if is_style_word(w) => 1,
            (Some("thin" | "medium" | "thick"), _) => 0,
            (_, [Token::Number(_) | Token::Dimension(..)]) => 0,
            _ => 2,
        };
        out[slot] = part.to_vec();
    }
    out
}

/// Turns a declaration into `(longhand, value)` pairs. Longhands pass through.
pub(crate) fn expand(name: &str, value: &[Token]) -> Vec<(String, Vec<Token>)> {
    let parts = components(value);
    let one = |name: &str, value: &[Token]| (name.to_owned(), value.to_vec());
    // CSS-wide keywords apply to every longhand.
    let global = matches!(
        keyword(value).as_deref(),
        Some("inherit" | "initial" | "unset" | "revert")
    );
    let sides = |prefix: &str, suffix: &str| -> Vec<(String, Vec<Token>)> {
        let values = if global {
            Some([value; 4])
        } else {
            four(&parts)
        };
        values.map_or_else(Vec::new, |values| {
            SIDES
                .iter()
                .zip(values)
                .map(|(side, v)| one(&format!("{prefix}-{side}{suffix}"), v))
                .collect()
        })
    };
    let border_side = |side: &str| {
        let [width, style, color] = if global {
            [value.to_vec(), value.to_vec(), value.to_vec()]
        } else {
            border_parts(&parts)
        };
        [
            (format!("border-{side}-width"), width),
            (format!("border-{side}-style"), style),
            (format!("border-{side}-color"), color),
        ]
    };

    match name {
        "margin" | "padding" => sides(name, ""),
        "inset" => {
            let values = if global {
                Some([value; 4])
            } else {
                four(&parts)
            };
            values.map_or_else(Vec::new, |values| {
                SIDES
                    .iter()
                    .zip(values)
                    .map(|(side, v)| one(side, v))
                    .collect()
            })
        }
        "overflow" => match parts[..] {
            [_] => vec![one("overflow-x", value), one("overflow-y", value)],
            [x, y] => vec![one("overflow-x", x), one("overflow-y", y)],
            _ => Vec::new(),
        },
        "border-width" => sides("border", "-width"),
        "border-style" => sides("border", "-style"),
        "border-color" => sides("border", "-color"),
        "border" => SIDES.into_iter().flat_map(border_side).collect(),
        "border-top" => border_side("top").into(),
        "border-right" => border_side("right").into(),
        "border-bottom" => border_side("bottom").into(),
        "border-left" => border_side("left").into(),
        // Only the color of a background is supported.
        "background" => {
            let color_part = parts
                .iter()
                .find(|p| color(p, Color::BLACK).is_some())
                .map(|p| p.to_vec())
                .unwrap_or_else(|| {
                    if global {
                        value.to_vec()
                    } else {
                        vec![Token::Ident("transparent".into())]
                    }
                });
            vec![("background-color".to_owned(), color_part)]
        }
        "text-decoration" => vec![one("text-decoration-line", value)],
        "list-style" => vec![one("list-style-type", value)],
        "font" => font_shorthand(value, &parts, global),
        _ => vec![one(name, value)],
    }
}

/// `font: [style] [weight] size[/line-height] family`
fn font_shorthand(value: &[Token], parts: &[&[Token]], global: bool) -> Vec<(String, Vec<Token>)> {
    let names = [
        "font-style",
        "font-weight",
        "font-size",
        "line-height",
        "font-family",
    ];
    if global {
        return names.map(|n| (n.to_owned(), value.to_vec())).into();
    }
    let ident = |w: &str| vec![Token::Ident(w.to_owned())];
    let mut style = ident("normal");
    let mut weight = ident("normal");
    let mut line = ident("normal");
    let is_size = |t: &Token| {
        matches!(t, Token::Dimension(..) | Token::Percentage(_))
            || matches!(t, Token::Ident(w) if size_keyword(w, 16.0).is_some())
    };
    for (index, part) in parts.iter().enumerate() {
        match keyword(part).as_deref() {
            Some("italic" | "oblique") => style = part.to_vec(),
            Some("bold" | "bolder" | "lighter") => weight = part.to_vec(),
            _ => {}
        }
        if matches!(part, [Token::Number(n)] if *n >= 1.0) {
            weight = part.to_vec();
        }
        if !is_size(&part[0]) {
            continue;
        }
        let size = part[..1].to_vec();
        let mut rest: Vec<Token> = part[1..].to_vec();
        for p in &parts[index + 1..] {
            rest.push(Token::Whitespace);
            rest.extend_from_slice(p);
        }
        let mut rest = rest.as_slice();
        while let [Token::Whitespace, tail @ ..] = rest {
            rest = tail;
        }
        if let [Token::Delim('/'), tail @ ..] = rest {
            let tail = tail.strip_prefix(&[Token::Whitespace]).unwrap_or(tail);
            let Some((first, tail)) = tail.split_first() else {
                return Vec::new();
            };
            line = vec![first.clone()];
            rest = tail;
        }
        while let [Token::Whitespace, tail @ ..] = rest {
            rest = tail;
        }
        if rest.is_empty() {
            return Vec::new();
        }
        let values = [style, weight, size, line, rest.to_vec()];
        return names.into_iter().map(str::to_owned).zip(values).collect();
    }
    Vec::new()
}

fn size_keyword(word: &str, parent: f32) -> Option<f32> {
    Some(match word.to_ascii_lowercase().as_str() {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" => 16.0,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        "xxx-large" => 48.0,
        "smaller" => parent / 1.2,
        "larger" => parent * 1.2,
        _ => return None,
    })
}

fn font_family(value: &[Token]) -> Option<FontFamily> {
    // The first family in the list that names something we can map.
    let mut any = false;
    for token in value {
        let name = match token {
            Token::Ident(w) | Token::String(w) => w.to_ascii_lowercase(),
            _ => continue,
        };
        any = true;
        if name.contains("mono") || matches!(name.as_str(), "courier" | "consolas" | "menlo") {
            return Some(FontFamily::Monospace);
        }
        if name == "serif" || matches!(name.as_str(), "times" | "georgia") {
            return Some(FontFamily::Serif);
        }
        if name.contains("sans")
            || matches!(
                name.as_str(),
                "system-ui"
                    | "-apple-system"
                    | "arial"
                    | "helvetica"
                    | "verdana"
                    | "inter"
                    | "roboto"
                    | "segoe"
            )
        {
            return Some(FontFamily::SansSerif);
        }
    }
    any.then_some(FontFamily::SansSerif)
}

/// What `apply` needs besides the style being built.
#[derive(Clone, Copy)]
pub(crate) struct Context<'a> {
    pub parent: &'a ComputedStyle,
    pub rem: f32,
    pub viewport: (f32, f32),
}

/// Copies one property from another style, for `inherit` and `initial`.
fn copy(name: &str, from: &ComputedStyle, to: &mut ComputedStyle) {
    macro_rules! sides {
        ($field:ident, $($suffix:ident)?) => {
            match name.split('-').nth(1) {
                Some("top") => to.$field.top$(.$suffix)? = from.$field.top$(.$suffix)?,
                Some("right") => to.$field.right$(.$suffix)? = from.$field.right$(.$suffix)?,
                Some("bottom") => to.$field.bottom$(.$suffix)? = from.$field.bottom$(.$suffix)?,
                _ => to.$field.left$(.$suffix)? = from.$field.left$(.$suffix)?,
            }
        };
    }
    match name {
        "color" => to.color = from.color,
        "font-size" => to.font_size = from.font_size,
        "font-weight" => to.font_weight = from.font_weight,
        "font-style" => to.italic = from.italic,
        "font-family" => to.font_family = from.font_family,
        "line-height" => to.line_height = from.line_height,
        "text-align" => to.text_align = from.text_align,
        "white-space" => to.white_space = from.white_space,
        "visibility" => to.visible = from.visible,
        "list-style-type" => to.list_style = from.list_style,
        "text-transform" => to.text_transform = from.text_transform,
        "text-decoration-line" => to.decoration = from.decoration,
        "display" => to.display = from.display,
        "background-color" => to.background = from.background,
        "border-radius" => to.border_radius = from.border_radius,
        "width" => to.width = from.width,
        "height" => to.height = from.height,
        "min-width" => to.min_width = from.min_width,
        "max-width" => to.max_width = from.max_width,
        "min-height" => to.min_height = from.min_height,
        "max-height" => to.max_height = from.max_height,
        "position" => to.position = from.position,
        "float" => to.float = from.float,
        "clear" => to.clear = from.clear,
        "top" => to.offsets.top = from.offsets.top,
        "right" => to.offsets.right = from.offsets.right,
        "bottom" => to.offsets.bottom = from.offsets.bottom,
        "left" => to.offsets.left = from.offsets.left,
        "z-index" => to.z_index = from.z_index,
        "overflow-x" => to.overflow_x = from.overflow_x,
        "overflow-y" => to.overflow_y = from.overflow_y,
        "box-sizing" => to.border_box = from.border_box,
        "opacity" => to.transparent = from.transparent,
        _ if name.starts_with("margin-") => sides!(margin,),
        _ if name.starts_with("padding-") => sides!(padding,),
        _ if name.ends_with("-width") => sides!(border, width),
        _ if name.ends_with("-style") => sides!(border, visible),
        _ if name.ends_with("-color") => sides!(border, color),
        _ => {}
    }
}

fn is_inherited(name: &str) -> bool {
    matches!(
        name,
        "color"
            | "font-size"
            | "font-weight"
            | "font-style"
            | "font-family"
            | "line-height"
            | "text-align"
            | "white-space"
            | "visibility"
            | "list-style-type"
            | "text-transform"
    )
}

fn edge<'a, T>(edges: &'a mut Edges<T>, side: &str) -> Option<&'a mut T> {
    Some(match side {
        "top" => &mut edges.top,
        "right" => &mut edges.right,
        "bottom" => &mut edges.bottom,
        "left" => &mut edges.left,
        _ => return None,
    })
}

/// Applies one longhand. An unsupported property or value changes nothing.
pub(crate) fn apply(style: &mut ComputedStyle, name: &str, value: &[Token], context: Context<'_>) {
    match keyword(value).as_deref() {
        Some("inherit") => return copy(name, context.parent, style),
        Some("initial") => return copy(name, &ComputedStyle::initial(), style),
        Some("unset" | "revert") => {
            let initial = ComputedStyle::initial();
            let from = if is_inherited(name) {
                context.parent
            } else {
                &initial
            };
            return copy(name, from, style);
        }
        _ => {}
    }
    // Nothing is set when parsing fails, so the `Option` result is unused.
    let _ = set(style, name, value, context);
}

fn set(style: &mut ComputedStyle, name: &str, value: &[Token], context: Context<'_>) -> Option<()> {
    let parts = components(value);
    let word = keyword(value);
    let word = word.as_deref();
    let units = Units {
        em: style.font_size,
        rem: context.rem,
        viewport: context.viewport,
    };
    let single = || (parts.len() == 1).then(|| parts[0]);
    let non_negative = || {
        length(single()?, units)
            .filter(|l| matches!(l, Length::Px(v) | Length::Percent(v) if *v >= 0.0))
    };
    // `auto` and `none` both mean "no constraint".
    let size = || match word {
        Some("auto" | "none") => Some(None),
        _ => non_negative().map(Some),
    };

    match name {
        "display" => {
            style.display = match word? {
                "none" => Display::None,
                "inline" | "contents" | "table-cell" => Display::Inline,
                "inline-block" | "inline-flex" | "inline-grid" | "inline-table" => {
                    Display::InlineBlock
                }
                "list-item" => Display::ListItem,
                // Flex, grid and tables are laid out as blocks for now.
                "block" | "flex" | "grid" | "flow-root" | "table" | "table-row"
                | "table-row-group" | "table-header-group" | "table-footer-group"
                | "table-caption" => Display::Block,
                _ => return None,
            }
        }
        "visibility" => {
            style.visible = match word? {
                "visible" => true,
                "hidden" | "collapse" => false,
                _ => return None,
            }
        }
        "opacity" => {
            style.transparent = match value {
                [Token::Number(n) | Token::Percentage(n)] => *n <= 0.0,
                _ => return None,
            }
        }
        "color" => style.color = color(single()?, context.parent.color)?,
        "background-color" => style.background = color(single()?, style.color)?,
        "font-size" => {
            let parent = context.parent.font_size;
            let px = match word.and_then(|w| size_keyword(w, parent)) {
                Some(px) => px,
                None => {
                    let units = Units {
                        em: parent,
                        ..units
                    };
                    non_negative()
                        .and_then(|_| length(single()?, units))?
                        .resolve(parent)
                }
            };
            style.font_size = px.min(1000.0);
        }
        "font-weight" => {
            style.font_weight = match (word, value) {
                (Some("normal"), _) => 400,
                (Some("bold"), _) => 700,
                (Some("bolder"), _) => (context.parent.font_weight + 300).min(900),
                (Some("lighter"), _) => context.parent.font_weight.saturating_sub(300).max(100),
                (None, [Token::Number(n)]) if (1.0..=1000.0).contains(n) => *n as u16,
                _ => return None,
            }
        }
        "font-style" => {
            style.italic = match word {
                Some("normal") => false,
                Some("italic" | "oblique") => true,
                _ => return None,
            }
        }
        "font-family" => style.font_family = font_family(value)?,
        "line-height" => {
            style.line_height = match (word, value) {
                (Some("normal"), _) => LineHeight::Normal,
                (_, [Token::Number(n)]) if *n >= 0.0 => LineHeight::Factor(*n),
                _ => LineHeight::Px(non_negative()?.resolve(style.font_size)),
            }
        }
        "text-align" => {
            style.text_align = match word? {
                "left" | "start" | "justify" => TextAlign::Left,
                "center" | "-webkit-center" => TextAlign::Center,
                "right" | "end" => TextAlign::Right,
                _ => return None,
            }
        }
        "white-space" => {
            style.white_space = match word? {
                "normal" => WhiteSpace::Normal,
                "nowrap" => WhiteSpace::NoWrap,
                "pre" => WhiteSpace::Pre,
                "pre-wrap" | "break-spaces" => WhiteSpace::PreWrap,
                "pre-line" => WhiteSpace::PreLine,
                _ => return None,
            }
        }
        "text-transform" => {
            style.text_transform = match word? {
                "none" => TextTransform::None,
                "uppercase" => TextTransform::Uppercase,
                "lowercase" => TextTransform::Lowercase,
                "capitalize" => TextTransform::Capitalize,
                _ => return None,
            }
        }
        "text-decoration-line" => {
            let mut own = Decoration::default();
            for part in &parts {
                match keyword(part).as_deref() {
                    Some("underline") => own.underline = true,
                    Some("line-through") => own.line_through = true,
                    _ => {}
                }
            }
            // Ancestors' decorations still show; a child cannot remove them.
            style.decoration = Decoration {
                underline: context.parent.decoration.underline || own.underline,
                line_through: context.parent.decoration.line_through || own.line_through,
            };
        }
        "list-style-type" => {
            style.list_style = parts.iter().find_map(|p| {
                Some(match keyword(p)?.as_str() {
                    "none" => ListStyle::None,
                    "disc" => ListStyle::Disc,
                    "circle" => ListStyle::Circle,
                    "square" => ListStyle::Square,
                    "decimal" => ListStyle::Decimal,
                    "lower-alpha" | "lower-latin" => ListStyle::LowerAlpha,
                    "upper-alpha" | "upper-latin" => ListStyle::UpperAlpha,
                    _ => return None,
                })
            })?;
        }
        "border-radius" => {
            // One radius for all corners; percentages are not supported.
            let Length::Px(px) = length(parts.first()?, units)? else {
                return None;
            };
            style.border_radius = px.max(0.0);
        }
        "width" => style.width = size()?,
        "height" => style.height = size()?,
        "min-width" => style.min_width = size()?,
        "max-width" => style.max_width = size()?,
        "min-height" => style.min_height = size()?,
        "max-height" => style.max_height = size()?,
        "float" => {
            style.float = match word? {
                "left" | "inline-start" => Float::Left,
                "right" | "inline-end" => Float::Right,
                "none" => Float::None,
                _ => return None,
            }
        }
        "clear" => {
            style.clear = match word? {
                "left" | "inline-start" => Clear::Left,
                "right" | "inline-end" => Clear::Right,
                "both" => Clear::Both,
                "none" => Clear::None,
                _ => return None,
            }
        }
        "position" => {
            style.position = match word? {
                "static" => Position::Static,
                "relative" => Position::Relative,
                "absolute" => Position::Absolute,
                "fixed" => Position::Fixed,
                "sticky" | "-webkit-sticky" => Position::Sticky,
                _ => return None,
            }
        }
        "top" | "right" | "bottom" | "left" => {
            // Unlike sizes, offsets may be negative.
            let offset = match word {
                Some("auto") => None,
                _ => Some(length(single()?, units)?),
            };
            *edge(&mut style.offsets, name)? = offset;
        }
        "z-index" => {
            style.z_index = match (word, value) {
                (Some("auto"), _) => None,
                (None, [Token::Number(n)]) if n.fract() == 0.0 => Some(*n as i32),
                _ => return None,
            }
        }
        "overflow-x" | "overflow-y" => {
            let overflow = match word? {
                "visible" => Overflow::Visible,
                "hidden" | "clip" => Overflow::Hidden,
                "auto" | "scroll" | "overlay" => Overflow::Scroll,
                _ => return None,
            };
            if name == "overflow-x" {
                style.overflow_x = overflow;
            } else {
                style.overflow_y = overflow;
            }
        }
        "box-sizing" => {
            style.border_box = match word? {
                "border-box" => true,
                "content-box" => false,
                _ => return None,
            }
        }
        _ => {
            if let Some(side) = name.strip_prefix("margin-") {
                let slot = edge(&mut style.margin, side)?;
                *slot = match word {
                    Some("auto") => None,
                    _ => Some(length(single()?, units)?),
                };
            } else if let Some(side) = name.strip_prefix("padding-") {
                let value = non_negative()?;
                *edge(&mut style.padding, side)? = value;
            } else {
                let (side, kind) = name.strip_prefix("border-")?.split_once('-')?;
                let text_color = style.color;
                let slot = edge(&mut style.border, side)?;
                match kind {
                    "width" => {
                        slot.width = match word {
                            Some("thin") => 1.0,
                            Some("medium") => 3.0,
                            Some("thick") => 5.0,
                            _ => match non_negative()? {
                                Length::Px(px) => px,
                                Length::Percent(_) => return None,
                            },
                        }
                    }
                    "style" => {
                        let word = word.filter(|w| is_style_word(w))?;
                        slot.visible = !matches!(word, "none" | "hidden");
                    }
                    "color" => {
                        slot.color = match word {
                            Some("currentcolor") => None,
                            _ => Some(color(single()?, text_color)?),
                        }
                    }
                    _ => return None,
                }
            }
        }
    }
    Some(())
}
