//! Applying declarations: shorthands expand to longhands, and each longhand
//! writes one field of [`ComputedStyle`].

use oxide_css::Token;

use std::sync::Arc;

use crate::logical;
use crate::svg;
use crate::transform::Transform;
use crate::{
    background::{self, Background},
    computed::*,
    grid::{self, GridStyle},
    values::{Length, Units, color, components, keyword, length},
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
    if let Some(physical) = logical::one(name) {
        return expand(&physical, value);
    }
    let parts = components(value);
    if let Some((names, each)) = logical::pair(name) {
        let values = match parts[..] {
            [start, end] if each => [start, end],
            _ if !each || parts.len() == 1 => [value, value],
            _ => return Vec::new(),
        };
        return names
            .iter()
            .zip(values)
            .flat_map(|(name, value)| expand(name, value))
            .collect();
    }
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
        "container" if global => ["container-name", "container-type"]
            .map(|longhand| (longhand.to_owned(), value.to_vec()))
            .into(),
        // `names / type`, the type being `normal` if not given.
        "container" => {
            let mut sides = value.splitn(2, |t| *t == Token::Delim('/'));
            let names = components(sides.next().unwrap_or_default()).join(&Token::Whitespace);
            let kind = match sides.next().map(components).as_deref() {
                None => vec![Token::Ident("normal".to_owned())],
                Some([kind]) => kind.to_vec(),
                Some(_) => return Vec::new(),
            };
            // One wrong half spoils the whole declaration.
            if !matches!(
                keyword(&kind).as_deref(),
                Some("normal" | "inline-size" | "size")
            ) {
                return Vec::new();
            }
            vec![one("container-name", &names), one("container-type", &kind)]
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
        "background" if !global => background::shorthand(value),
        "background" => ["color", "image", "position", "size", "repeat"]
            .map(|part| (format!("background-{part}"), value.to_vec()))
            .into(),
        "flex" => flex_shorthand(value, &parts, global),
        "flex-flow" => {
            let pick = |words: &[&str], fallback: &str| {
                parts
                    .iter()
                    .find(|p| keyword(p).is_some_and(|w| words.contains(&w.as_str())))
                    .map_or_else(|| vec![Token::Ident(fallback.to_owned())], |p| p.to_vec())
            };
            if global {
                vec![one("flex-direction", value), one("flex-wrap", value)]
            } else {
                vec![
                    (
                        "flex-direction".to_owned(),
                        pick(&["row", "row-reverse", "column", "column-reverse"], "row"),
                    ),
                    (
                        "flex-wrap".to_owned(),
                        pick(&["nowrap", "wrap", "wrap-reverse"], "nowrap"),
                    ),
                ]
            }
        }
        "gap" | "grid-gap" => match parts[..] {
            [_] => vec![one("row-gap", value), one("column-gap", value)],
            [row, column] => vec![one("row-gap", row), one("column-gap", column)],
            _ => Vec::new(),
        },
        "place-content" => match parts[..] {
            [_] => vec![one("align-content", value), one("justify-content", value)],
            [align, justify] => vec![one("align-content", align), one("justify-content", justify)],
            _ => Vec::new(),
        },
        "place-items" => parts
            .first()
            .map(|&align| {
                let justify = parts.get(1).copied().unwrap_or(align);
                vec![one("align-items", align), one("justify-items", justify)]
            })
            .unwrap_or_default(),
        "place-self" => parts
            .first()
            .map(|&align| {
                let justify = parts.get(1).copied().unwrap_or(align);
                vec![one("align-self", align), one("justify-self", justify)]
            })
            .unwrap_or_default(),
        "grid-row-gap" => vec![one("row-gap", value)],
        "grid-column-gap" => vec![one("column-gap", value)],
        "grid-column" | "grid-row" | "grid-area" if !global => grid::lines_shorthand(name, value),
        "grid-column" | "grid-row" => ["start", "end"]
            .map(|end| (format!("{name}-{end}"), value.to_vec()))
            .into(),
        "grid-area" => ["row-start", "column-start", "row-end", "column-end"]
            .map(|end| (format!("grid-{end}"), value.to_vec()))
            .into(),
        // Only the form of `grid` that sets the templates.
        "grid-template" | "grid" if !global => grid::template_shorthand(value),
        "grid-template" | "grid" => ["rows", "columns", "areas"]
            .map(|part| (format!("grid-template-{part}"), value.to_vec()))
            .into(),
        "text-decoration" => vec![one("text-decoration-line", value)],
        "mask" | "-webkit-mask" | "-webkit-mask-image" => vec![one("mask-image", value)],
        "list-style" => vec![one("list-style-type", value)],
        "font" => font_shorthand(value, &parts, global),
        _ => vec![one(name, value)],
    }
}

/// `flex: none | [grow shrink? || basis]`
fn flex_shorthand(value: &[Token], parts: &[&[Token]], global: bool) -> Vec<(String, Vec<Token>)> {
    let names = ["flex-grow", "flex-shrink", "flex-basis"];
    if global {
        return names.map(|n| (n.to_owned(), value.to_vec())).into();
    }
    let number = |n: f32| vec![Token::Number(n)];
    let auto = vec![Token::Ident("auto".to_owned())];
    let values = match keyword(value).as_deref() {
        Some("none") => [number(0.0), number(0.0), auto],
        Some("auto") => [number(1.0), number(1.0), auto],
        _ => {
            let mut factors = Vec::new();
            let mut basis = None;
            for part in parts {
                match part {
                    // A third number can only be a zero basis.
                    [Token::Number(n)] if factors.len() < 2 => factors.push(*n),
                    _ if basis.is_none() => basis = Some(part.to_vec()),
                    _ => return Vec::new(),
                }
            }
            if factors.is_empty() && basis.is_none() {
                return Vec::new();
            }
            [
                number(factors.first().copied().unwrap_or(1.0)),
                number(factors.get(1).copied().unwrap_or(1.0)),
                // With only factors given, items start from nothing.
                basis.unwrap_or_else(|| vec![Token::Percentage(0.0)]),
            ]
        }
    };
    names.into_iter().map(str::to_owned).zip(values).collect()
}

/// The first word of a `justify-content` or `align-content` value.
fn distribution(word: &str) -> Option<Distribution> {
    Some(match word {
        "normal" | "stretch" => Distribution::Normal,
        "flex-start" | "start" | "left" | "baseline" => Distribution::Start,
        "flex-end" | "end" | "right" => Distribution::End,
        "center" => Distribution::Center,
        "space-between" => Distribution::SpaceBetween,
        "space-around" => Distribution::SpaceAround,
        "space-evenly" => Distribution::SpaceEvenly,
        _ => return None,
    })
}

fn alignment(word: &str) -> Option<Align> {
    Some(match word {
        "normal" | "stretch" => Align::Stretch,
        "flex-start" | "start" | "self-start" | "baseline" => Align::Start,
        "flex-end" | "end" | "self-end" => Align::End,
        "center" => Align::Center,
        _ => return None,
    })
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

/// Whether a declaration is one this engine acts on, as `@supports` asks.
pub(crate) fn supports(name: &str, value: &[Token]) -> bool {
    // What a variable holds is not known until it is used.
    if name.starts_with("--") || crate::uses_var(value) {
        return true;
    }
    let initial = ComputedStyle::initial();
    let context = Context {
        parent: &initial,
        rem: initial.font_size,
        viewport: (1024.0, 768.0),
    };
    let longhands = expand(name, value);
    !longhands.is_empty()
        && longhands.iter().all(|(name, value)| {
            svg::is_svg(name)
                || matches!(
                    keyword(value).as_deref(),
                    Some("inherit" | "initial" | "unset" | "revert")
                )
                || set(&mut initial.clone(), name, value, context).is_some()
        })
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
        "text-align" => {
            to.text_align = from.text_align;
            to.align_blocks = from.align_blocks;
        }
        "white-space" => to.white_space = from.white_space,
        "text-indent" => to.text_indent = from.text_indent,
        "transform" | "-webkit-transform" | "translate" | "scale" => {
            if to.transform.is_some() || from.transform.is_some() {
                let mut transform = to.transform.as_deref().cloned().unwrap_or_default();
                match &from.transform {
                    Some(from) => transform.copy(name, from),
                    None => transform.copy(name, &Transform::default()),
                }
                to.transform = (!transform.is_none()).then(|| Arc::new(transform));
            }
        }
        "appearance" | "-webkit-appearance" | "-moz-appearance" => to.plain = from.plain,
        "visibility" => to.visible = from.visible,
        "list-style-type" => to.list_style = from.list_style,
        "text-transform" => to.text_transform = from.text_transform,
        "text-decoration-line" => to.decoration = from.decoration,
        "display" => to.display = from.display,
        "background-color" => to.background = from.background,
        "background-image" | "background-position" | "background-size" | "background-repeat" => {
            if to.background_images.is_some() || from.background_images.is_some() {
                let target = Arc::make_mut(to.background_images.get_or_insert_default());
                match &from.background_images {
                    Some(from) => background::copy(name, from, target),
                    None => background::copy(name, &Background::default(), target),
                }
            }
        }
        "border-radius" => to.border_radius = from.border_radius,
        "width" => to.width = from.width,
        "height" => to.height = from.height,
        "min-width" => to.min_width = from.min_width,
        "max-width" => to.max_width = from.max_width,
        "min-height" => to.min_height = from.min_height,
        "max-height" => to.max_height = from.max_height,
        "position" => to.position = from.position,
        "container-type" => to.container_type = from.container_type,
        "container-name" => to.container_names.clone_from(&from.container_names),
        "float" => to.float = from.float,
        "mask-image" => to.masked = from.masked,
        "vertical-align" => to.vertical_align = from.vertical_align,
        "border-collapse" => to.border_collapse = from.border_collapse,
        "border-spacing" => to.border_spacing = from.border_spacing,
        "flex-direction" => to.flex.direction = from.flex.direction,
        "flex-wrap" => to.flex.wrap = from.flex.wrap,
        "justify-content" => to.flex.justify_content = from.flex.justify_content,
        "align-content" => to.flex.align_content = from.flex.align_content,
        "align-items" => to.flex.align_items = from.flex.align_items,
        "align-self" => to.flex.align_self = from.flex.align_self,
        "flex-grow" => to.flex.grow = from.flex.grow,
        "flex-shrink" => to.flex.shrink = from.flex.shrink,
        "flex-basis" => to.flex.basis = from.flex.basis,
        "order" => to.flex.order = from.flex.order,
        "row-gap" => to.flex.row_gap = from.flex.row_gap,
        "column-gap" => to.flex.column_gap = from.flex.column_gap,
        _ if is_grid(name) => {
            if to.grid.is_some() || from.grid.is_some() {
                let target = Arc::make_mut(to.grid.get_or_insert_with(initial_grid));
                grid::copy(name, from.grid(), target);
            }
        }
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

fn is_grid(name: &str) -> bool {
    name.starts_with("grid-") || matches!(name, "justify-items" | "justify-self")
}

fn initial_grid() -> Arc<GridStyle> {
    Arc::new(ComputedStyle::initial().grid().clone())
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
            | "border-collapse"
            | "border-spacing"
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
    if svg::is_svg(name) {
        Arc::make_mut(style.svg.get_or_insert_default()).set(name, value);
        return;
    }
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
            .filter(|l| !matches!(l, Length::Px(v) | Length::Percent(v) if *v < 0.0))
    };
    // `auto` and `none` both mean "no constraint".
    let size = || match word {
        Some("auto" | "none") => Some(None),
        _ => non_negative().map(Some),
    };

    if is_grid(name) {
        // Worked on apart, so that a bad value changes nothing.
        let mut changed = style.grid().clone();
        grid::set(&mut changed, name, value, units, alignment)?;
        style.grid = Some(Arc::new(changed));
        return Some(());
    }

    match name {
        "display" => {
            style.display = match word? {
                "none" => Display::None,
                "contents" => Display::Contents,
                "inline" => Display::Inline,
                "inline-block" => Display::InlineBlock,
                "grid" => Display::Grid,
                "inline-grid" => Display::InlineGrid,
                "flex" | "-webkit-flex" => Display::Flex,
                "inline-flex" => Display::InlineFlex,
                "list-item" => Display::ListItem,
                "table" => Display::Table,
                "inline-table" => Display::InlineTable,
                "table-caption" => Display::TableCaption,
                "table-header-group" => Display::TableHeaderGroup,
                "table-row-group" => Display::TableRowGroup,
                "table-footer-group" => Display::TableFooterGroup,
                "table-row" => Display::TableRow,
                "table-cell" => Display::TableCell,
                "table-column" | "table-column-group" => Display::None,
                "block" | "flow-root" => Display::Block,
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
            };
            // SVG shapes are drawn partly see-through.
            Arc::make_mut(style.svg.get_or_insert_default()).set(name, value);
        }
        "color" => style.color = color(single()?, context.parent.color)?,
        "background-color" => style.background = color(single()?, style.color)?,
        "background-image" | "background-position" | "background-size" | "background-repeat" => {
            // Worked on apart, so that a bad value changes nothing.
            let mut changed = match &style.background_images {
                Some(images) => (**images).clone(),
                None => Background::default(),
            };
            background::set(&mut changed, name, value, units, style.color)?;
            style.background_images = Some(Arc::new(changed));
        }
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
            let word = word?;
            let unprefixed = word
                .strip_prefix("-webkit-")
                .or_else(|| word.strip_prefix("-moz-"));
            style.text_align = match unprefixed.unwrap_or(word) {
                "left" | "start" | "justify" => TextAlign::Left,
                "center" => TextAlign::Center,
                "right" | "end" => TextAlign::Right,
                _ => return None,
            };
            style.align_blocks = unprefixed.is_some();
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
                    "disclosure-closed" => ListStyle::DisclosureClosed,
                    "disclosure-open" => ListStyle::DisclosureOpen,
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
        "flex-direction" => {
            style.flex.direction = match word? {
                "row" => FlexDirection::Row,
                "row-reverse" => FlexDirection::RowReverse,
                "column" => FlexDirection::Column,
                "column-reverse" => FlexDirection::ColumnReverse,
                _ => return None,
            }
        }
        "flex-wrap" => {
            style.flex.wrap = match word? {
                "nowrap" => FlexWrap::NoWrap,
                "wrap" => FlexWrap::Wrap,
                "wrap-reverse" => FlexWrap::WrapReverse,
                _ => return None,
            }
        }
        // `safe` and `unsafe` may come before the keyword, so take the last.
        "justify-content" => {
            style.flex.justify_content = distribution(&keyword(parts.last()?)?)?;
        }
        "align-content" => {
            style.flex.align_content = distribution(&keyword(parts.last()?)?)?;
        }
        "align-items" => style.flex.align_items = alignment(&keyword(parts.last()?)?)?,
        "align-self" => {
            style.flex.align_self = match word {
                Some("auto") => None,
                _ => Some(alignment(&keyword(parts.last()?)?)?),
            }
        }
        "flex-grow" | "flex-shrink" => {
            let [Token::Number(n)] = value else {
                return None;
            };
            let factor = (*n >= 0.0).then_some(*n)?;
            if name == "flex-grow" {
                style.flex.grow = factor;
            } else {
                style.flex.shrink = factor;
            }
        }
        "flex-basis" => {
            style.flex.basis = match word {
                Some("auto" | "content" | "max-content") => None,
                _ => Some(non_negative()?),
            }
        }
        "order" => {
            style.flex.order = match value {
                [Token::Number(n)] if n.fract() == 0.0 => *n as i32,
                _ => return None,
            }
        }
        "row-gap" | "column-gap" => {
            let gap = match word {
                Some("normal") => Length::ZERO,
                _ => non_negative()?,
            };
            if name == "row-gap" {
                style.flex.row_gap = gap;
            } else {
                style.flex.column_gap = gap;
            }
        }
        "vertical-align" => {
            style.vertical_align = match word {
                Some("top" | "text-top") => VerticalAlign::Top,
                Some("middle") => VerticalAlign::Middle,
                Some("bottom" | "text-bottom") => VerticalAlign::Bottom,
                _ => VerticalAlign::Baseline,
            }
        }
        "border-collapse" => {
            style.border_collapse = match word? {
                "collapse" => true,
                "separate" => false,
                _ => return None,
            }
        }
        "border-spacing" => {
            let pixels = |part: &[Token]| match length(part, units)? {
                Length::Px(px) if px >= 0.0 => Some(px),
                _ => None,
            };
            let horizontal = pixels(parts.first()?)?;
            let vertical = match parts.get(1) {
                Some(part) => pixels(part)?,
                None => horizontal,
            };
            style.border_spacing = (horizontal, vertical);
        }
        "mask-image" => style.masked = word != Some("none"),
        "text-indent" => style.text_indent = length(single()?, units)?,
        "transform" | "-webkit-transform" | "translate" | "scale" => {
            // Worked on apart, so that a bad value changes nothing.
            let mut transform = style.transform.as_deref().cloned().unwrap_or_default();
            transform.set(name, value, units)?;
            style.transform = (!transform.is_none()).then(|| Arc::new(transform));
        }
        "appearance" | "-webkit-appearance" | "-moz-appearance" => {
            style.plain = word? == "none";
        }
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
        "container-type" => {
            style.container_type = match word? {
                "normal" => ContainerType::Normal,
                "inline-size" => ContainerType::InlineSize,
                "size" => ContainerType::Size,
                _ => return None,
            }
        }
        "container-name" => {
            let names = parts
                .iter()
                .map(|part| match part {
                    [Token::Ident(name)] => Some(name.clone()),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            if names.is_empty() {
                return None;
            }
            let none = names.len() == 1 && names[0].eq_ignore_ascii_case("none");
            style.container_names = (!none).then(|| names.into());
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
                                _ => return None,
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
