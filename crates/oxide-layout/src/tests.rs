use oxide_css::{MediaContext, Stylesheet};
use oxide_style::style_document;

use super::*;

/// Every character is half as wide as the font size.
struct Fixed;

impl TextMeasurer for Fixed {
    fn width(&mut self, text: &str, font: Font) -> f32 {
        text.chars().count() as f32 * font.size / 2.0
    }
}

/// Lays `html` out 400px wide with no body margin and 10px text on 10px lines,
/// so each character is 5px wide.
fn run(css: &str, html: &str) -> (Document, Layout) {
    let doc = oxide_html::parse(html);
    let base = "body { margin: 0; font-size: 10px; line-height: 1 }";
    let sheets = [Stylesheet::parse(base), Stylesheet::parse(css)];
    let styles = style_document(&doc, &sheets, &MediaContext::default());
    let result = layout(&doc, &styles, (400.0, 300.0), &mut Fixed);
    (doc, result)
}

fn find(fragment: &BoxFragment, node: NodeId) -> Option<&BoxFragment> {
    if fragment.node == Some(node) {
        return Some(fragment);
    }
    match &fragment.content {
        Content::Boxes(children) => children.iter().find_map(|c| find(c, node)),
        Content::Lines(_) => None,
    }
}

fn rect((doc, layout): &(Document, Layout), id: &str) -> Rect {
    let node = doc.element_by_id(id).unwrap();
    find(layout.root.as_ref().unwrap(), node).unwrap().rect
}

fn all_lines(fragment: &BoxFragment, out: &mut Vec<Line>) {
    match &fragment.content {
        Content::Boxes(children) => children.iter().for_each(|c| all_lines(c, out)),
        Content::Lines(lines) => out.extend(lines.iter().cloned()),
    }
}

/// The text of each line, runs joined.
fn text(result: &(Document, Layout)) -> Vec<String> {
    let mut lines = Vec::new();
    all_lines(result.1.root.as_ref().unwrap(), &mut lines);
    lines
        .iter()
        .map(|l| l.runs.iter().map(|r| r.text.as_str()).collect())
        .collect()
}

#[test]
fn box_model_and_auto_margins() {
    let result = run(
        "#a { width: 100px; height: 20px; padding: 5px; border: 1px solid; margin: 0 auto }
         #b { max-width: 50%; margin: 10px auto; height: 4px }
         #c { box-sizing: border-box; width: 100px; padding: 0 10px; height: 2px }",
        "<div id=a></div><div id=b></div><div id=c></div>",
    );
    assert_eq!(
        rect(&result, "a"),
        Rect {
            x: 144.0,
            y: 0.0,
            width: 112.0,
            height: 32.0
        }
    );
    assert_eq!(
        rect(&result, "b"),
        Rect {
            x: 100.0,
            y: 42.0,
            width: 200.0,
            height: 4.0
        }
    );
    assert_eq!(rect(&result, "c").width, 100.0);
}

#[test]
fn adjoining_margins_collapse() {
    let result = run(
        "div { height: 10px } #a { margin-bottom: 20px } #b { margin-top: 5px }
         #c { margin-top: -5px }",
        "<div id=a></div><div id=b></div><div id=c></div>",
    );
    assert_eq!(rect(&result, "b").y, 30.0);
    assert_eq!(rect(&result, "c").y, 35.0);
}

#[test]
fn child_margins_pass_through_open_edges_only() {
    let result = run(
        "section { margin: 4px 0 } p { margin: 10px 0; height: 10px }
         #closed { padding-top: 1px }",
        "<div style='height:1px'></div><section id=open><p id=a></p></section>\
         <section id=closed><p id=b></p></section>",
    );
    assert_eq!(rect(&result, "open").y, 11.0);
    assert_eq!(rect(&result, "a").y, 11.0);
    assert_eq!(rect(&result, "closed").y, 31.0);
    assert_eq!(rect(&result, "b").y, 42.0);
}

#[test]
fn text_wraps_and_collapses_white_space() {
    // 80px holds 16 characters.
    let result = run(
        "p { width: 80px; margin: 0 }",
        "<p>  one two\n\n   three <b> four</b>   five-six seventeenseventeen x  </p>",
    );
    assert_eq!(
        text(&result),
        ["one two three", "four five-six", "seventeenseventeen", "x"]
    );
}

#[test]
fn adjacent_inline_elements_do_not_break_a_word() {
    let result = run("p { width: 30px }", "<p>aa <b>bb</b><i>cc</i></p>");
    assert_eq!(text(&result), ["aa", "bbcc"]);
}

#[test]
fn preformatted_text_keeps_spaces_and_newlines() {
    let result = run("pre { width: 10px }", "<pre>  a  b\n\n c</pre>");
    assert_eq!(text(&result), ["  a  b", "", " c"]);
}

#[test]
fn breaks_and_inline_padding() {
    let result = run(
        "span { padding: 0 10px }",
        "<p>a<br>b <span>c</span>d<br></p>",
    );
    assert_eq!(text(&result), ["a", "b cd"]);
    let mut lines = Vec::new();
    all_lines(result.1.root.as_ref().unwrap(), &mut lines);
    let xs: Vec<f32> = lines[1].runs.iter().map(|r| r.x).collect();
    assert_eq!(xs, [0.0, 20.0, 35.0]);
}

#[test]
fn alignment() {
    let result = run(
        "#c { text-align: center } #r { text-align: right }",
        "<div id=c>abcd</div><div id=r>abcd</div>",
    );
    let mut lines = Vec::new();
    all_lines(result.1.root.as_ref().unwrap(), &mut lines);
    assert_eq!(lines[0].runs[0].x, 190.0);
    assert_eq!(lines[1].runs[0].x, 380.0);
}

#[test]
fn mixed_content_gets_anonymous_boxes() {
    let result = run("", "<div id=outer>before<div id=inner>in</div>after</div>");
    assert_eq!(text(&result), ["before", "in", "after"]);
    assert_eq!(rect(&result, "inner").y, 10.0);
    assert_eq!(rect(&result, "outer").height, 30.0);
}

#[test]
fn links_and_list_markers() {
    let result = run(
        "",
        "<ol start=3><li><a href=x>go</a> now<li value=9>then<li>last</ol>",
    );
    let (doc, layout) = &result;
    let mut lines = Vec::new();
    all_lines(layout.root.as_ref().unwrap(), &mut lines);
    let link = doc.elements_by_tag("a").next();
    assert_eq!(lines[0].runs[0].link, link);
    assert_eq!(lines[0].runs[1].link, None);

    fn markers(f: &BoxFragment, out: &mut Vec<String>) {
        out.extend(f.marker.as_ref().map(|m| m.text.clone()));
        if let Content::Boxes(children) = &f.content {
            children.iter().for_each(|c| markers(c, out));
        }
    }
    let mut found = Vec::new();
    markers(layout.root.as_ref().unwrap(), &mut found);
    assert_eq!(found, ["3.", "9.", "10."]);
}

#[test]
fn deeply_nested_input_fits_a_small_stack() {
    // Test threads have 2 MiB stacks, the smallest the engine should meet.
    let html = format!("{}x", "<div><span>".repeat(5_000));
    let result = run("", &html);
    assert!(result.1.root.is_some());
}
