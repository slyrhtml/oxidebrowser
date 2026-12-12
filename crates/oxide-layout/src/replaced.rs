//! Sizing images.

use oxide_style::{ComputedStyle, Length};

use crate::block::{Containing, padding};

/// The content width and height of an image. `natural` is its own size, and
/// `forced` is what the caller has already decided.
pub(crate) fn replaced_size(
    style: &ComputedStyle,
    natural: Option<(f32, f32)>,
    containing: Containing,
    forced: (Option<f32>, Option<f32>),
) -> (f32, f32) {
    let border = style.border_width();
    let padding = padding(style, containing.width);
    let sides = border.left + border.right + padding.left + padding.right;
    let extra = border.top + border.bottom + padding.top + padding.bottom;
    let inner = |px: f32, edges: f32| {
        if style.border_box {
            (px - edges).max(0.0)
        } else {
            px
        }
    };
    let across = |length: Option<Length>| length.map(|l| inner(l.resolve(containing.width), sides));
    // A percentage of an unknown height counts as not given.
    let down = |length: Option<Length>| {
        let px = match length? {
            Length::Px(px) => px,
            Length::Percent(percent) => containing.height? * percent / 100.0,
        };
        Some(inner(px, extra))
    };

    let (set_width, set_height) = (
        forced.0.or_else(|| across(style.width)),
        forced.1.or_else(|| down(style.height)),
    );
    let (natural_width, natural_height) =
        natural.unwrap_or((set_width.unwrap_or(0.0), set_height.unwrap_or(0.0)));
    // Height over width.
    let ratio =
        (natural_width > 0.0 && natural_height > 0.0).then(|| natural_height / natural_width);
    let tall = |width: f32| ratio.map_or(natural_height, |r| width * r);
    let wide = |height: f32| ratio.map_or(natural_width, |r| height / r);
    let (mut width, mut height) = match (set_width, set_height) {
        (Some(width), Some(height)) => (width, height),
        (Some(width), None) => (width, tall(width)),
        (None, Some(height)) => (wide(height), height),
        (None, None) => (natural_width, natural_height),
    };

    // A limit on one side scales the other, unless that one was set.
    let limited = across(style.max_width).map_or(width, |max| width.min(max));
    let limited = limited.max(across(style.min_width).unwrap_or(0.0));
    if forced.0.is_none() && limited != width {
        width = limited;
        if set_height.is_none() {
            height = tall(width);
        }
    }
    let limited = down(style.max_height).map_or(height, |max| height.min(max));
    let limited = limited.max(down(style.min_height).unwrap_or(0.0));
    if forced.1.is_none() && limited != height {
        height = limited;
        if set_width.is_none() {
            width = wide(height);
        }
    }
    (width.max(0.0), height.max(0.0))
}

/// The narrowest an image can be, and the width it would like.
pub(crate) fn widths(style: &ComputedStyle, natural: Option<(f32, f32)>) -> (f32, f32) {
    let unbounded = Containing {
        width: 1.0e7,
        height: None,
    };
    let percent = |length: Option<Length>| matches!(length, Some(Length::Percent(_)));
    let width = if percent(style.width) {
        natural.map_or(0.0, |n| n.0)
    } else {
        replaced_size(style, natural, unbounded, (None, None)).0
    };
    // One that scales with its container can be made as narrow as needed.
    let narrowest = if percent(style.width) || percent(style.max_width) {
        0.0
    } else {
        width
    };
    (narrowest, width)
}
