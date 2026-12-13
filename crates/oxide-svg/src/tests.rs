use super::*;

const CLEAR: [u8; 4] = [0, 0, 0, 0];
const BLACK: [u8; 4] = [0, 0, 0, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// A 10 by 10 picture with `body` inside, drawn at its own size.
fn draw(body: &str) -> Vec<u8> {
    let text = format!("<svg width=\"10\" height=\"10\">{body}</svg>");
    let scene = parse(text.as_bytes()).expect("an svg element");
    scene.rasterize(10, 10)
}

fn at(pixels: &[u8], x: usize, y: usize) -> [u8; 4] {
    let i = (y * 10 + x) * 4;
    pixels[i..i + 4].try_into().unwrap()
}

#[test]
fn shapes_fill_their_area() {
    let p = draw(r#"<rect x="1" y="1" width="4" height="4"/>"#);
    assert_eq!(at(&p, 1, 1), BLACK);
    assert_eq!(at(&p, 4, 4), BLACK);
    assert_eq!((at(&p, 0, 0), at(&p, 5, 5)), (CLEAR, CLEAR));

    let p = draw(r##"<circle cx="5" cy="5" r="5" fill="#f00"/>"##);
    assert_eq!(at(&p, 5, 5), RED);
    assert_eq!(at(&p, 0, 0), CLEAR);
    // The edge is smoothed.
    let edge = at(&p, 1, 1)[3];
    assert!(edge > 0 && edge < 255, "{edge}");

    let p = draw(r#"<path d="M0 0H10V10z" fill="blue"/>"#);
    assert_eq!((at(&p, 8, 2), at(&p, 2, 8)), (BLUE, CLEAR));
}

#[test]
fn edges_cover_part_of_a_pixel() {
    let p = draw(r#"<rect x="0.5" y="0" width="1" height="10"/>"#);
    assert_eq!((at(&p, 0, 5)[3], at(&p, 1, 5)[3]), (128, 128));
}

#[test]
fn shapes_outside_the_picture_are_cut_off() {
    let p = draw(r#"<rect x="-100" y="-100" width="105" height="300"/>"#);
    assert_eq!(
        (at(&p, 0, 0), at(&p, 4, 9), at(&p, 5, 0)),
        (BLACK, BLACK, CLEAR)
    );
    let p = draw(r#"<path d="M-50 5 5-50 60 5 5 60Z"/>"#);
    assert!(p.chunks(4).all(|c| c == BLACK));
}

#[test]
fn the_two_fill_rules() {
    let path = "M0 0H10V10H0Z M3 3H7V7H3Z";
    let p = draw(&format!(r#"<path d="{path}"/>"#));
    assert_eq!(at(&p, 5, 5), BLACK);
    let p = draw(&format!(r#"<path d="{path}" fill-rule="evenodd"/>"#));
    assert_eq!((at(&p, 5, 5), at(&p, 1, 1)), (CLEAR, BLACK));
}

#[test]
fn strokes_have_width_joins_and_ends() {
    let line = |extra: &str| {
        draw(&format!(
            r#"<path d="M2 5H8" fill="none" stroke="black" stroke-width="2" {extra}/>"#
        ))
    };
    let p = line("");
    assert_eq!((at(&p, 2, 4), at(&p, 7, 5)), (BLACK, BLACK));
    assert_eq!(
        (at(&p, 1, 5), at(&p, 5, 3), at(&p, 8, 5)),
        (CLEAR, CLEAR, CLEAR)
    );
    let p = line(r#"stroke-linecap="square""#);
    assert_eq!((at(&p, 1, 5), at(&p, 8, 5)), (BLACK, BLACK));
    let p = line(r#"stroke-dasharray="2""#);
    assert_eq!(
        (at(&p, 2, 5), at(&p, 4, 5), at(&p, 6, 5)),
        (BLACK, CLEAR, BLACK)
    );

    // A mitred corner reaches the outside point; a bevelled one does not.
    let corner = |join: &str| {
        draw(&format!(
            r#"<path d="M2 9V2H9" fill="none" stroke="black" stroke-width="4" stroke-linejoin="{join}"/>"#
        ))
    };
    assert_eq!(at(&corner("miter"), 0, 0), BLACK);
    assert_eq!(at(&corner("bevel"), 0, 0), CLEAR);
    let round = at(&corner("round"), 0, 0)[3];
    assert!(round < 128, "{round}");
}

#[test]
fn view_boxes_scale_and_center() {
    let scene = parse(br#"<svg viewBox="0 0 5 3"><rect width="5" height="3"/></svg>"#).unwrap();
    assert_eq!(scene.natural(), (5.0, 3.0));
    // In a square, a wide view sits in the middle.
    let p = scene.rasterize(10, 10);
    assert_eq!((at(&p, 0, 1), at(&p, 9, 8)), (CLEAR, CLEAR));
    assert_eq!((at(&p, 0, 2), at(&p, 9, 7)), (BLACK, BLACK));

    let sized = parse(br#"<svg width="20" viewBox="0 0 4 2"/>"#).unwrap();
    assert_eq!(sized.natural(), (20.0, 10.0));
    let bare = parse(b"<svg/>").unwrap();
    assert_eq!(bare.natural(), (300.0, 150.0));
}

#[test]
fn groups_pass_down_paint_and_transforms() {
    let p = draw(
        r#"<g fill="red" transform="translate(5 0)">
             <rect width="2" height="2"/>
             <rect y="5" width="2" height="2" style="fill: blue"/>
           </g>
           <rect width="1" height="1" transform="scale(2) rotate(90) translate(0,-1)"/>"#,
    );
    assert_eq!(
        (at(&p, 5, 0), at(&p, 5, 5), at(&p, 0, 0)),
        (RED, BLUE, BLACK)
    );
}

#[test]
fn use_brings_in_symbols_and_passes_paint_to_them() {
    let p = draw(
        r##"<defs>
              <rect id="r" width="2" height="2"/>
              <symbol id="s" viewBox="0 0 1 1"><rect width="1" height="1"/></symbol>
            </defs>
            <use href="#r" x="1" y="1" fill="red"/>
            <use xlink:href="#s" x="5" width="4" height="4" fill="blue"/>
            <use href="#missing"/>"##,
    );
    assert_eq!((at(&p, 1, 1), at(&p, 8, 3)), (RED, BLUE));
    assert_eq!(at(&p, 0, 0), CLEAR);
    // A use of itself ends.
    draw(r##"<g id="a"><use href="#a"/><use href="#a"/><rect width="1" height="1"/></g>"##);
}

#[test]
fn styles_in_the_file_apply() {
    let p = draw(
        r#"<style><![CDATA[ .a { fill: red } #b { fill: none; stroke: blue; stroke-width: 2px } ]]></style>
           <rect class="a" width="3" height="3"/>
           <rect id="b" x="5" y="5" width="4" height="4" fill="green"/>"#,
    );
    assert_eq!(
        (at(&p, 1, 1), at(&p, 5, 6), at(&p, 7, 7)),
        (RED, BLUE, CLEAR)
    );
}

#[test]
fn opacity_and_current_color() {
    let p = draw(r#"<g opacity="0.5"><rect width="10" height="10" fill-opacity="50%"/></g>"#);
    assert_eq!(at(&p, 0, 0)[3], 64);
    let p = draw(r#"<g color="red"><rect width="10" height="10" fill="currentColor"/></g>"#);
    assert_eq!(at(&p, 0, 0), RED);
    let p = draw(r#"<rect width="10" height="10" opacity="0"/>"#);
    assert_eq!(at(&p, 0, 0), CLEAR);
}

#[test]
fn gradients_run_across_shapes() {
    let p = draw(
        r##"<linearGradient id="g"><stop offset="0" stop-color="red"/>
              <stop offset="100%" stop-color="blue"/></linearGradient>
            <rect width="10" height="5" fill="url(#g)"/>
            <radialGradient id="r" gradientUnits="userSpaceOnUse" cx="5" cy="8" r="2">
              <stop stop-color="red"/><stop offset="1" stop-color="red" stop-opacity="0"/>
            </radialGradient>
            <rect y="6" width="10" height="4" fill="url(#r)"/>"##,
    );
    let (left, right) = (at(&p, 0, 2), at(&p, 9, 2));
    assert!(left[0] > 230 && left[2] < 25, "{left:?}");
    assert!(right[2] > 230 && right[0] < 25, "{right:?}");
    assert!(at(&p, 5, 8)[3] > 150);
    assert_eq!(at(&p, 0, 9), CLEAR);
    // A missing one falls back.
    let p = draw(r##"<rect width="10" height="10" fill="url(#none) blue"/>"##);
    assert_eq!(at(&p, 0, 0), BLUE);
}

#[test]
fn only_svg_is_recognised() {
    assert!(is_svg(b"<svg/>"));
    assert!(is_svg(
        b"\xEF\xBB\xBF <?xml version=\"1.0\"?>\n<!-- x --><SVG xmlns='a'>"
    ));
    assert!(!is_svg(b"\x89PNG<svg"));
    assert!(!is_svg(b"<html><body>"));
    assert!(parse(b"<html>").is_none());
}

#[test]
fn without_a_view_box_a_styled_size_is_the_space() {
    let doc = oxide_html::parse(
        r##"<svg style="width: 10px; height: 10px">
             <symbol id="s" viewBox="0 0 2 2"><rect width="2" height="2"/></symbol>
             <use href="#s"/>
           </svg>"##,
    );
    let styles = crate::scene::file_styles(&doc);
    let svg = doc.elements_by_tag("svg").next().unwrap();
    let scene = from_element(&doc, &styles, svg, &ids(&doc));
    assert_eq!(scene.natural(), (10.0, 10.0));
    let pixels = scene.rasterize(10, 10);
    assert!(pixels.chunks(4).all(|c| c == BLACK));
}
