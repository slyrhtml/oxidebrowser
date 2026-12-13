use oxide_css::{MediaContext, Stylesheet};
use oxide_layout::TextMeasurer;
use oxide_style::style_document;

use super::*;

/// Every character is half as wide as the font size.
struct Fixed;

impl TextMeasurer for Fixed {
    fn width(&mut self, text: &str, font: Font) -> f32 {
        text.chars().count() as f32 * font.size / 2.0
    }
}

fn run(css: &str, html: &str) -> (Document, DisplayList) {
    let doc = oxide_html::parse(html);
    let base = "body { margin: 0; font-size: 10px; line-height: 1 }";
    let sheets = [Stylesheet::parse(base), Stylesheet::parse(css)];
    let styles = style_document(&doc, &sheets, &MediaContext::default());
    let layout = oxide_layout::layout(
        &doc,
        &styles,
        (400.0, 300.0),
        &Default::default(),
        &Default::default(),
        &mut Fixed,
    );
    let list = paint(
        &doc,
        &styles,
        &layout,
        (800.0, 600.0),
        &Images::new(),
        &mut |_| None,
    );
    (doc, list)
}

const RED: Color = Color::rgb(255, 0, 0);
const GREEN: Color = Color::rgb(0, 128, 0);
const BLUE: Color = Color::rgb(0, 0, 255);

/// The order in which colored boxes and words are painted.
fn order(list: &DisplayList) -> Vec<String> {
    list.items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Rect { color, .. } => [(RED, "red"), (GREEN, "green"), (BLUE, "blue")]
                .iter()
                .find(|c| c.0 == *color)
                .map(|c| c.1.to_owned()),
            DisplayItem::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn block_backgrounds_come_before_text_and_positioned_boxes_after() {
    let (_, list) = run(
        "#a { background: red; position: relative }
         #b { background: green } #c { background: blue }",
        "<div id=a>one</div><div id=b>two</div><div id=c>three</div>",
    );
    assert_eq!(
        order(&list),
        ["green", "blue", "two", "three", "red", "one"]
    );
}

#[test]
fn z_index_orders_stacking_contexts() {
    let (_, list) = run(
        "div { position: absolute; top: 0; width: 10px; height: 10px }
         #top { z-index: 5; background: red }
         #under { z-index: -1; background: green }
         #nested { z-index: 1 }
         #inner { z-index: 100; background: blue }",
        "<div id=top></div><div id=under></div>\
         <div id=nested><div id=inner></div></div>text",
    );
    // A high z-index cannot escape a lower stacking context.
    assert_eq!(order(&list), ["green", "text", "blue", "red"]);
}

#[test]
fn overflow_clips_drawing_clicks_and_page_height() {
    let (doc, list) = run(
        "#box { height: 20px; width: 100px; overflow: hidden }
         a { display: block; height: 30px }",
        "<div id=box><a href=x>first</a><a id=second href=y>second</a></div>",
    );
    assert_eq!(list.height, 20.0);
    let placements = list.placements([0.0, 0.0], [400.0, 300.0], &ScrollOffsets::new());
    assert!(list.target_at([2.0, 5.0], &placements).is_some());
    assert_eq!(list.target_at([2.0, 35.0], &placements), None);
    assert_eq!(
        list.scroller_at([2.0, 5.0], [0.0, 1.0], &placements, &ScrollOffsets::new()),
        None
    );
    assert!(doc.element_by_id("second").is_some());
}

#[test]
fn scroll_boxes_move_their_content() {
    let (doc, list) = run(
        "#box { height: 20px; width: 100px; overflow: auto }
         a { display: block; height: 30px }",
        "<div id=box><a href=x>first</a><a id=second href=y>second</a></div>",
    );
    let (node, max) = (doc.element_by_id("box").unwrap(), [0.0, 40.0]);
    let mut offsets = ScrollOffsets::new();
    let placements = list.placements([0.0, 0.0], [400.0, 300.0], &offsets);
    assert_eq!(
        list.scroller_at([2.0, 5.0], [0.0, 1.0], &placements, &offsets),
        Some((node, max))
    );
    assert_eq!(
        list.scroller_at([2.0, 5.0], [0.0, -1.0], &placements, &offsets),
        None
    );

    offsets.insert(node, [0.0, 30.0]);
    let placements = list.placements([0.0, 0.0], [400.0, 300.0], &offsets);
    assert_eq!(
        list.target_at([2.0, 5.0], &placements),
        doc.element_by_id("second")
    );
}

#[test]
fn fixed_boxes_stay_put_and_cover_links() {
    let (doc, list) = run(
        "#bar { position: fixed; top: 0; left: 0; width: 400px; height: 20px;
                background: red }
         p { margin: 0; height: 1000px }",
        "<div id=bar></div><p><a href=x>link</a></p>",
    );
    assert_eq!(list.height, 1000.0);
    let offsets = ScrollOffsets::new();
    let at_top = list.placements([0.0, 0.0], [400.0, 300.0], &offsets);
    assert_eq!(
        list.target_at([2.0, 5.0], &at_top),
        None,
        "covered by the bar"
    );
    // Scrolled down, the bar has moved with the viewport and the link has not.
    let scrolled = list.placements([0.0, 100.0], [400.0, 300.0], &offsets);
    assert_eq!(
        list.target_at([2.0, 5.0], &scrolled),
        doc.elements_by_tag("a").next()
    );
}

#[test]
fn overflow_on_the_body_does_not_clip() {
    let (_, list) = run(
        "html, body { height: 100%; overflow: hidden }",
        "<div style='height:900px'></div>",
    );
    assert!(list.frames.is_empty());
    assert_eq!(list.height, 900.0);
}

#[test]
fn background_images_are_sized_placed_and_clipped() {
    let doc = oxide_html::parse("<!DOCTYPE html><body><div></div>");
    let css = "body { margin: 0 }
        div { width: 100px; height: 50px; border: 5px solid; background-image: url(i) }";
    // The image is 20 by 10.
    let bitmap = Arc::new(Bitmap::new(1, 1, (20, 10), vec![0; 4]));
    let draw = |extra: &str| {
        let sheets = [Stylesheet::parse(css), Stylesheet::parse(extra)];
        let styles = style_document(&doc, &sheets, &MediaContext::default());
        let layout = oxide_layout::layout(
            &doc,
            &styles,
            (400.0, 300.0),
            &Default::default(),
            &Default::default(),
            &mut Fixed,
        );
        let list = paint(
            &doc,
            &styles,
            &layout,
            (400.0, 300.0),
            &Images::new(),
            &mut |_| Some(bitmap.clone()),
        );
        let found = list.items.iter().find_map(|item| match item {
            DisplayItem::Image { rect, tile, .. } => Some((
                [rect.x, rect.y, rect.width, rect.height],
                [tile.x, tile.y, tile.width, tile.height],
            )),
            _ => None,
        });
        found.expect("the image is drawn")
    };
    // Tiled from the padding box, out under the border.
    assert_eq!(draw(""), ([0.0, 0.0, 110.0, 60.0], [5.0, 5.0, 20.0, 10.0]));
    assert_eq!(
        draw("div { background-repeat: no-repeat; background-position: right 4px center }"),
        ([81.0, 25.0, 20.0, 10.0], [81.0, 25.0, 20.0, 10.0])
    );
    assert_eq!(
        draw("div { background-size: cover; background-position: center }").1,
        [5.0, 5.0, 100.0, 50.0]
    );
    assert_eq!(
        draw("div { background-size: 50% auto }").1,
        [5.0, 5.0, 50.0, 25.0]
    );
    // A sprite: only what falls within the box is drawn.
    assert_eq!(
        draw("div { background-repeat: no-repeat; background-position: -12px 0 }").0,
        [0.0, 5.0, 13.0, 10.0]
    );
    // The page's own image reaches as far as the viewport.
    assert_eq!(
        draw("body { background-image: url(i) } div { background-image: none }").0,
        [0.0, 0.0, 400.0, 300.0]
    );
}

#[test]
fn gradients_become_strips_of_color_laid_across_the_box() {
    let draw = |gradient: &str| {
        let css = format!("div {{ width: 100px; height: 50px; background-image: {gradient} }}");
        let (_, list) = run(&css, "<div></div>");
        let found = list.items.iter().find_map(|item| match item {
            DisplayItem::Image { bitmap, ramp, .. } => Some((bitmap.clone(), ramp.unwrap())),
            _ => None,
        });
        found.expect("the gradient is drawn")
    };
    // The color at a position from 0 to 1 along the strip.
    let at = |bitmap: &Bitmap, along: f32| {
        let i = ((along * bitmap.width as f32) as usize).min(bitmap.width as usize - 1) * 4;
        let p = &bitmap.rgba[i..i + 4];
        [p[0], p[1], p[2], p[3]]
    };

    let (bitmap, ramp) = draw("linear-gradient(to right, red, blue)");
    assert_eq!(
        (ramp.origin, ramp.per_pixel, ramp.radial),
        ([0.0, 25.0], [0.01, 0.0], false)
    );
    assert_eq!(at(&bitmap, 0.0), [255, 0, 0, 255]);
    assert_eq!(at(&bitmap, 1.0), [0, 0, 255, 255]);

    // A hard edge, and stops out of order that move up to the one before.
    let (bitmap, _) = draw("linear-gradient(red 75%, blue 25%)");
    assert_eq!(at(&bitmap, 0.74), [255, 0, 0, 255]);
    assert_eq!(at(&bitmap, 0.76), [0, 0, 255, 255]);

    // Fading out keeps the color.
    let (bitmap, _) = draw("linear-gradient(red, transparent)");
    let middle = at(&bitmap, 0.5);
    assert_eq!(&middle[..3], [255, 0, 0]);
    assert!((126..=129).contains(&middle[3]), "{middle:?}");

    // A repeating one covers a single period.
    let (bitmap, ramp) = draw("repeating-linear-gradient(red 0 10px, blue 10px 20px)");
    assert!(ramp.repeating);
    assert_eq!((ramp.start, ramp.scale), (0.0, 2.5));
    assert_eq!(at(&bitmap, 0.25), [255, 0, 0, 255]);
    assert_eq!(at(&bitmap, 0.75), [0, 0, 255, 255]);

    let (_, ramp) = draw("radial-gradient(circle farthest-side, red, blue)");
    assert_eq!(
        (ramp.origin, ramp.per_pixel, ramp.radial),
        ([50.0, 25.0], [0.02, 0.02], true)
    );
}

#[test]
fn generated_boxes_paint_in_document_order_and_click_as_their_element() {
    // The element is positioned too, and its ::after must end up over it and
    // over what is inside it.
    let (doc, list) = run(
        "#a { position: relative; background: green; display: block; height: 20px }
         #in { position: relative; background: red; height: 10px; width: 10px; display: block }
         #a::after { content: ''; position: absolute; top: 0; left: 0; width: 30px;
                     height: 20px; background: blue }",
        "<a id=a href=x><span id=in></span></a>",
    );
    assert_eq!(order(&list), ["green", "red", "blue"]);
    let placements = list.placements([0.0, 0.0], [400.0, 300.0], &ScrollOffsets::new());
    assert_eq!(
        list.target_at([25.0, 5.0], &placements),
        doc.element_by_id("a")
    );
}

#[test]
fn a_transformed_box_stacks_above_the_boxes_around_it() {
    let (_, list) = run(
        "#a { background: red; transform: translateY(5px) }
         #a div { position: relative; z-index: 9; background: blue; height: 5px }
         #b { background: green; position: relative; z-index: 1; height: 5px }",
        "<div id=a><div></div>one</div><div id=b></div>",
    );
    // What is inside cannot rise past a box outside, however high its z-index.
    assert_eq!(order(&list), ["red", "one", "blue", "green"]);
}
