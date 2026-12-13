//! Borders whose edges differ in color, which meet on a diagonal. Pages draw
//! triangles this way, out of a box with no content and see-through sides.

use oxide_style::{Color, Edges};

/// The most strips one edge is cut into.
const MAX_STRIPS: f32 = 64.0;

/// Whether two edges that meet at a corner differ, so that where they meet can
/// be seen.
pub(crate) fn needs_mitres(widths: Edges<f32>, colors: Edges<Color>) -> bool {
    let differ = |a: (f32, Color), b: (f32, Color)| a.0 > 0.0 && b.0 > 0.0 && a.1 != b.1;
    let top = (widths.top, colors.top);
    let right = (widths.right, colors.right);
    let bottom = (widths.bottom, colors.bottom);
    let left = (widths.left, colors.left);
    differ(top, right) || differ(right, bottom) || differ(bottom, left) || differ(left, top)
}

/// The four edges of a border as thin rectangles, each edge a trapezoid from
/// the outer corners to the inner ones. `rect` is x, y, width and height, and
/// everything is in device pixels.
pub(crate) fn strips(
    rect: [f32; 4],
    widths: Edges<f32>,
    colors: Edges<Color>,
) -> Vec<([f32; 4], Color)> {
    let [x, y, width, height] = rect;
    let mut out = Vec::new();
    // `outer` is where an edge starts, going `inward`; its ends move in by
    // `from` and `to` of their full inset as it goes.
    let mut edge = |across: bool, outer: f32, inward: f32, thick: f32, color: Color| {
        if thick <= 0.0 || color.a == 0 {
            return;
        }
        let (start, length, from, to) = if across {
            (x, width, widths.left, widths.right)
        } else {
            (y, height, widths.top, widths.bottom)
        };
        let count = thick.ceil().min(MAX_STRIPS);
        // Strips begin and end on whole pixels, so that no seams show.
        let cut = |i: f32| (outer + inward * thick * i / count).round();
        let mut i = 0.0;
        while i < count {
            let (near, far) = (cut(i), cut(i + 1.0));
            let deep = (i + 0.5) / count;
            let begin = start + from * deep;
            let span = length - (from + to) * deep;
            if far != near && span > 0.0 {
                let (low, size) = (near.min(far), (far - near).abs());
                out.push(if across {
                    ([begin, low, span, size], color)
                } else {
                    ([low, begin, size, span], color)
                });
            }
            i += 1.0;
        }
    };
    edge(true, y, 1.0, widths.top, colors.top);
    edge(true, y + height, -1.0, widths.bottom, colors.bottom);
    edge(false, x, 1.0, widths.left, colors.left);
    edge(false, x + width, -1.0, widths.right, colors.right);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLEAR: Color = Color::TRANSPARENT;
    const BLACK: Color = Color::BLACK;

    #[test]
    fn a_box_with_no_content_makes_a_triangle() {
        let widths = Edges {
            top: 4.0,
            right: 4.0,
            bottom: 0.0,
            left: 4.0,
        };
        let colors = Edges {
            top: BLACK,
            right: CLEAR,
            bottom: CLEAR,
            left: CLEAR,
        };
        assert!(needs_mitres(widths, colors));
        let made = strips([10.0, 20.0, 8.0, 4.0], widths, colors);
        let rects: Vec<[f32; 4]> = made.iter().map(|s| s.0).collect();
        // Narrower with each row down, and centered.
        assert_eq!(
            rects,
            [
                [10.5, 20.0, 7.0, 1.0],
                [11.5, 21.0, 5.0, 1.0],
                [12.5, 22.0, 3.0, 1.0],
                [13.5, 23.0, 1.0, 1.0],
            ]
        );
    }

    #[test]
    fn edges_of_one_color_need_no_mitres() {
        let widths = Edges {
            top: 2.0,
            right: 2.0,
            bottom: 2.0,
            left: 2.0,
        };
        let colors = Edges {
            top: BLACK,
            right: BLACK,
            bottom: BLACK,
            left: BLACK,
        };
        assert!(!needs_mitres(widths, colors));
    }
}
