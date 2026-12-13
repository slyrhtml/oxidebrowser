//! Properties named for the direction of text rather than of the screen.
//!
//! Only left-to-right, top-to-bottom writing is supported, so "inline" is
//! always horizontal and its start is always the left.

/// The physical name of a property that names one side or size by the flow of
/// text, such as `margin-inline-start`.
pub(crate) fn one(name: &str) -> Option<String> {
    let size = match name {
        "inline-size" => "width",
        "min-inline-size" => "min-width",
        "max-inline-size" => "max-width",
        "block-size" => "height",
        "min-block-size" => "min-height",
        "max-block-size" => "max-height",
        "inset-inline-start" => "left",
        "inset-inline-end" => "right",
        "inset-block-start" => "top",
        "inset-block-end" => "bottom",
        _ => "",
    };
    if !size.is_empty() {
        return Some(size.to_owned());
    }
    let (kind, rest) = name.split_once('-')?;
    if !matches!(kind, "margin" | "padding" | "border") {
        return None;
    }
    let (side, after) = [
        ("inline-start", "left"),
        ("inline-end", "right"),
        ("block-start", "top"),
        ("block-end", "bottom"),
    ]
    .into_iter()
    .find_map(|(from, side)| Some((side, rest.strip_prefix(from)?)))?;
    (after.is_empty() || after.starts_with('-')).then(|| format!("{kind}-{side}{after}"))
}

/// The two physical properties that a property for both ends of an axis sets,
/// and whether it may be given a value for each.
pub(crate) fn pair(name: &str) -> Option<([String; 2], bool)> {
    let (kind, rest) = name.split_once('-')?;
    let (sides, after) = match rest.split_once('-') {
        Some((axis, after)) => (axis, format!("-{after}")),
        None => (rest, String::new()),
    };
    let sides = match sides {
        "inline" => ["left", "right"],
        "block" => ["top", "bottom"],
        _ => return None,
    };
    let names = match (kind, after.as_str()) {
        ("margin" | "padding", "") => sides.map(|side| format!("{kind}-{side}")),
        ("inset", "") => sides.map(str::to_owned),
        // `border-inline` gives both sides the same width, style and color.
        ("border", "") => return Some((sides.map(|side| format!("border-{side}")), false)),
        ("border", "-width" | "-style" | "-color") => {
            sides.map(|side| format!("border-{side}{after}"))
        }
        _ => return None,
    };
    Some((names, true))
}
