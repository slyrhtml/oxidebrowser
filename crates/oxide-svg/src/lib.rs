//! Oxide's SVG reader and rasterizer.
//!
//! Drawn: paths and the basic shapes, filled and stroked with colors and linear
//! or radial gradients, groups, transforms, view boxes, `<use>` and
//! `<symbol>`, and styles from attributes and stylesheets. Not drawn: text,
//! embedded pictures, clipping, masks, patterns, markers, filters and
//! animation.

mod geometry;
mod path;
mod raster;
mod scene;

pub use raster::MAX_SIDE;
pub use scene::{Ids, Scene, from_element, ids};

/// Whether a file's bytes look like an SVG picture.
pub fn is_svg(bytes: &[u8]) -> bool {
    let start = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let first = start.iter().find(|c| !c.is_ascii_whitespace());
    first == Some(&b'<')
        && start[..start.len().min(4096)]
            .windows(4)
            .any(|w| w.eq_ignore_ascii_case(b"<svg"))
}

/// Reads an SVG file. `None` if there is no `<svg>` element in it.
pub fn parse(bytes: &[u8]) -> Option<Scene> {
    let text = String::from_utf8_lossy(bytes);
    let doc = oxide_html::parse(text.trim_start_matches('\u{FEFF}'));
    let root = doc.elements_by_tag("svg").next()?;
    let styles = scene::file_styles(&doc);
    Some(from_element(&doc, &styles, root, &ids(&doc)))
}

#[cfg(test)]
mod tests;
