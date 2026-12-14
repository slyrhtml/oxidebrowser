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
    let doc = oxide_html::parse(&format!("<!DOCTYPE html>{html}"));
    let base = "body { margin: 0; font-size: 10px; line-height: 1 }";
    let sheets = [Stylesheet::parse(base), Stylesheet::parse(css)];
    let styles = style_document(&doc, &sheets, &MediaContext::default());
    let result = layout(
        &doc,
        &styles,
        (400.0, 300.0),
        &ImageSizes::new(),
        &Default::default(),
        &mut Fixed,
    );
    (doc, result)
}

fn find(fragment: &BoxFragment, node: NodeId) -> Option<&BoxFragment> {
    if fragment.node == Some(node) {
        return Some(fragment);
    }
    let held = fragment.floats.iter().chain(&fragment.positioned);
    let inside: Vec<&BoxFragment> = match &fragment.content {
        Content::Replaced => Vec::new(),
        Content::Boxes(children) => children.iter().chain(held).collect(),
        Content::Lines(lines) => lines.iter().flat_map(|l| &l.boxes).chain(held).collect(),
    };
    inside.into_iter().find_map(|c| find(c, node))
}

fn rect((doc, layout): &(Document, Layout), id: &str) -> Rect {
    let node = doc.element_by_id(id).unwrap();
    find(layout.root.as_ref().unwrap(), node).unwrap().rect
}

fn all_lines_ref<'a>(fragment: &'a BoxFragment, out: &mut Vec<&'a Line>) {
    match &fragment.content {
        Content::Boxes(children) => children.iter().for_each(|c| all_lines_ref(c, out)),
        Content::Lines(lines) => out.extend(lines),
        Content::Replaced => {}
    }
}

/// The text of each line, runs joined.
fn text(result: &(Document, Layout)) -> Vec<String> {
    let mut lines = Vec::new();
    all_lines_ref(result.1.root.as_ref().unwrap(), &mut lines);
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
    all_lines_ref(result.1.root.as_ref().unwrap(), &mut lines);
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
    all_lines_ref(result.1.root.as_ref().unwrap(), &mut lines);
    assert_eq!(lines[0].runs[0].x, 190.0);
    assert_eq!(lines[1].runs[0].x, 380.0);
}

#[test]
fn text_indent_moves_only_the_first_line() {
    let result = run(
        "#a { text-indent: 30px; width: 60px } #b { text-indent: -9999px }
         #c { display: inline-block; text-indent: 10% } #d { display: inline-block; text-indent: 7px }",
        "<div id=a>abcd efgh ijkl</div><div id=b>gone for good</div><div id=c>abcd</div>\
         <div><span id=d>abcd</span></div>",
    );
    let mut lines = Vec::new();
    all_lines_ref(result.1.root.as_ref().unwrap(), &mut lines);
    // The indent leaves room for one word; the next line has the full width.
    assert_eq!(text(&result)[..2], ["abcd", "efgh ijkl"]);
    assert_eq!((lines[0].runs[0].x, lines[1].runs[0].x), (30.0, 0.0));
    // Pushed out of sight, and no longer wrapping.
    assert_eq!(text(&result)[2], "gone for good");
    assert_eq!(lines[2].runs[0].x, -9999.0);
    // A shrink-to-fit box makes room for a fixed indent.
    assert_eq!(rect(&result, "d").width, 27.0);
}

#[test]
fn generated_boxes_flow_with_the_content() {
    let result = run(
        "#a::before { content: '[' } #a::after { content: ']' }
         span::after { content: '!'; padding-left: 5px }
         #b::before { content: 'head'; display: block }",
        "<div id=a>mid <span>dle</span></div><div id=b>body</div>",
    );
    assert_eq!(text(&result), ["[mid dle!]", "head", "body"]);
}

#[test]
fn a_generated_box_can_clear_floats_and_be_positioned() {
    let result = run(
        "#f { float: left; width: 20px; height: 40px }
         #clearfix::after { content: ''; display: table; clear: both }
         #holder { position: relative; height: 30px }
         #holder::after { content: ''; position: absolute; top: 4px; right: 8px;
                          border-top: 5px solid black; border-left: 5px solid transparent;
                          border-right: 5px solid transparent }",
        "<div id=clearfix><div id=f></div></div><div id=holder></div>",
    );
    // Without the generated box the float would stick out of its parent.
    assert_eq!(rect(&result, "clearfix").height, 40.0);
    let holder = result.0.element_by_id("holder").unwrap();
    let holder = find(result.1.root.as_ref().unwrap(), holder).unwrap();
    let arrow = holder.positioned[0].rect;
    assert_eq!((arrow.x, arrow.y), (382.0, 44.0));
    assert_eq!((arrow.width, arrow.height), (10.0, 5.0));
}

#[test]
fn a_drop_down_is_as_wide_as_its_widest_choice() {
    let result = run(
        "select { font-size: 10px; padding: 0; border: 0 }",
        "<select id=s><option>ab</option><option>abcdefgh</option></select>",
    );
    assert_eq!(rect(&result, "s").width, 40.0);
}

#[test]
fn transforms_move_a_box_and_its_contents_without_moving_others() {
    let result = run(
        "div { height: 20px; width: 100px }
         #a { transform: translate(50%, 5px) } #in { height: 10px }
         #dialog { position: absolute; top: 150px; left: 200px; width: 40px;
                   transform: translate(-50%, -50%) }
         #holder { transform: translateX(7px) }
         #corner { position: absolute; top: 0; left: 0; width: 5px }
         span { display: inline-block; transform: translateY(3px) }",
        "<div id=a><div id=in>x</div></div><div id=b></div><div id=dialog></div>\
         <div id=holder><div id=corner></div></div><p><span id=s>y</span></p>",
    );
    let at = |id| (rect(&result, id).x, rect(&result, id).y);
    assert_eq!(at("a"), (50.0, 5.0));
    assert_eq!(at("in"), (50.0, 5.0));
    assert_eq!(at("b"), (0.0, 20.0));
    // The usual way to center a box.
    assert_eq!(at("dialog"), (180.0, 140.0));
    // Positioned boxes are placed against a transformed one and go with it.
    assert_eq!(at("corner"), (7.0, 40.0));
    let p = rect(&result, "s");
    assert_eq!(p.y, 73.0);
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
    all_lines_ref(layout.root.as_ref().unwrap(), &mut lines);
    let link = doc.elements_by_tag("a").next();
    assert_eq!(lines[0].runs[0].target, link);
    assert_eq!(lines[0].runs[1].target, None);
    assert_eq!(markers(&result), ["3.", "9.", "10."]);
}

fn markers((_, layout): &(Document, Layout)) -> Vec<String> {
    fn gather(f: &BoxFragment, out: &mut Vec<String>) {
        out.extend(f.marker.as_ref().map(|m| m.text.clone()));
        if let Content::Boxes(children) = &f.content {
            children.iter().for_each(|c| gather(c, out));
        }
    }
    let mut found = Vec::new();
    gather(layout.root.as_ref().unwrap(), &mut found);
    found
}

#[test]
fn deeply_nested_input_fits_a_small_stack() {
    // Test threads have 2 MiB stacks, the smallest the engine should meet.
    let html = format!("{}x", "<div><span>".repeat(5_000));
    let result = run("", &html);
    assert!(result.1.root.is_some());
}

#[test]
fn text_flows_around_floats() {
    // 100px holds 20 characters, 70px beside the float holds 14.
    let result = run(
        "div { width: 100px } #f { float: left; width: 30px; height: 15px }",
        "<div><span id=f></span>aaaa bbbb cccc dddd eeee ffff gggg</div>",
    );
    assert_eq!(text(&result), ["aaaa bbbb cccc", "dddd eeee ffff", "gggg"]);
    let mut lines = Vec::new();
    all_lines_ref(result.1.root.as_ref().unwrap(), &mut lines);
    let xs: Vec<f32> = lines.iter().map(|l| l.rect.x).collect();
    // The third line starts below the float.
    assert_eq!(xs, [30.0, 30.0, 0.0]);
}

#[test]
fn floats_stack_wrap_and_clear() {
    let result = run(
        "body { width: 100px } div { height: 10px }
         .l { float: left; width: 40px } #r { float: right; width: 20px }
         #c { clear: both }",
        "<div class=l id=a></div><div class=l id=b></div><div id=r></div>\
         <div class=l id=d></div><div id=c></div>",
    );
    assert_eq!(rect(&result, "a").x, 0.0);
    assert_eq!(rect(&result, "b").x, 40.0);
    assert_eq!(rect(&result, "r").x, 80.0);
    // No room beside them for another 40px.
    assert_eq!((rect(&result, "d").x, rect(&result, "d").y), (0.0, 10.0));
    assert_eq!(rect(&result, "c").y, 20.0);
}

#[test]
fn a_box_with_its_own_context_contains_and_avoids_floats() {
    let result = run(
        "body { width: 100px } #f { float: left; width: 30px; height: 40px }
         #beside { overflow: hidden; height: 5px }
         #outer { overflow: hidden } #g { float: right; width: 10px; height: 25px }",
        "<div id=f></div><div id=beside></div><div style='clear:both'></div>\
         <div id=outer><div id=g></div></div>",
    );
    assert_eq!(rect(&result, "beside").x, 30.0);
    assert_eq!(rect(&result, "beside").width, 70.0);
    assert_eq!(rect(&result, "outer").height, 25.0);
}

#[test]
fn inline_blocks_shrink_to_fit_and_sit_in_lines() {
    let result = run(
        "body { width: 100px } span { display: inline-block; padding: 0 5px }
         #tall { height: 30px; vertical-align: baseline }",
        "<div id=line>ab <span id=a>cd</span> <span id=tall>efg</span> \
         <span id=wrapped>a long inline block that wraps inside itself</span></div>",
    );
    let a = rect(&result, "a");
    assert_eq!((a.x, a.width), (15.0, 20.0));
    let tall = rect(&result, "tall");
    assert_eq!((tall.x, tall.width, tall.height), (40.0, 25.0, 30.0));
    let wrapped = rect(&result, "wrapped");
    // Its padding comes out of the 100px available.
    assert_eq!((wrapped.x, wrapped.width), (0.0, 100.0));
    assert!(wrapped.height > 10.0);
}

/// The `x` and width of each box named.
fn across(result: &(Document, Layout), ids: &[&str]) -> Vec<(f32, f32)> {
    ids.iter()
        .map(|id| (rect(result, id).x, rect(result, id).width))
        .collect()
}

#[test]
fn flex_rows_share_space_by_grow_and_shrink() {
    let result = run(
        "body { width: 100px } div { display: flex; height: 10px }
         #a { flex: 1 } #b { flex: 3 } #c { width: 20px; flex: none }
         #d, #e { width: 80px } #e { flex-shrink: 3 }",
        "<div><p id=a></p><p id=b></p><p id=c></p></div><div><p id=d></p><p id=e></p></div>\
         <style>p { margin: 0 }</style>",
    );
    assert_eq!(
        across(&result, &["a", "b", "c"]),
        [(0.0, 20.0), (20.0, 60.0), (80.0, 20.0)]
    );
    assert_eq!(across(&result, &["d", "e"]), [(0.0, 65.0), (65.0, 35.0)]);
}

#[test]
fn flex_items_do_not_shrink_below_their_longest_word() {
    let result = run(
        "body { width: 100px } div { display: flex } #a { flex-basis: 100px }
         #b { flex-basis: 100px }",
        "<div><span id=a>abcdefghijklmnop</span><span id=b>cd</span></div>",
    );
    assert_eq!(across(&result, &["a", "b"]), [(0.0, 80.0), (80.0, 20.0)]);
}

#[test]
fn flex_justifies_aligns_and_honors_auto_margins() {
    let result = run(
        "body { width: 100px } .row { display: flex; height: 40px; gap: 4px }
         i { display: block; width: 10px; height: 10px }
         #j { justify-content: space-between; align-items: center }
         #last { margin-left: auto } #e { align-self: flex-end }
         #s { height: auto }",
        "<div class=row id=j><i id=a></i><i id=b></i><i id=c></i></div>\
         <div class=row><i id=s></i><i id=e></i><i id=last></i></div>",
    );
    assert_eq!(
        across(&result, &["a", "b", "c"]),
        [(0.0, 10.0), (45.0, 10.0), (90.0, 10.0)]
    );
    assert_eq!(rect(&result, "a").y, 15.0);
    assert_eq!(rect(&result, "s").height, 40.0);
    assert_eq!(rect(&result, "e").y, 70.0);
    assert_eq!(rect(&result, "last").x, 90.0);
}

#[test]
fn flex_wraps_into_lines() {
    let result = run(
        "body { width: 100px } #f { display: flex; flex-wrap: wrap; row-gap: 5px }
         p { width: 40px; height: 10px; margin: 0 }",
        "<div id=f><p id=a></p><p id=b></p><p id=c></p></div>",
    );
    assert_eq!(rect(&result, "c").x, 0.0);
    assert_eq!(rect(&result, "c").y, 15.0);
    assert_eq!(rect(&result, "f").height, 25.0);
}

#[test]
fn flex_columns_stack_and_fill_a_minimum_height() {
    let result = run(
        "#f { display: flex; flex-direction: column; min-height: 100px; width: 50px }
         #main { flex: 1 } p { margin: 0 }",
        "<div id=f><p id=head>ab</p><p id=main></p><p id=foot>cd</p></div>",
    );
    assert_eq!(rect(&result, "head").height, 10.0);
    assert_eq!(rect(&result, "main").height, 80.0);
    assert_eq!(rect(&result, "foot").y, 90.0);
    assert_eq!(rect(&result, "foot").width, 50.0);
}

#[test]
fn nested_flex_containers_stay_fast() {
    let open = "<div style='display:flex'><div style='display:flex;flex-direction:column'>";
    let html = format!("{}text{}", open.repeat(20), "</div></div>".repeat(20));
    let started = std::time::Instant::now();
    let result = run("", &html);
    assert_eq!(text(&result), ["text"]);
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
}

/// Table cells have 1px of padding and 2px between them by default; this
/// removes both.
const BARE: &str = "body { width: 200px } table { border-spacing: 0 } td { padding: 0 } ";

#[test]
fn table_columns_fit_their_content_and_align_across_rows() {
    let result = run(
        BARE,
        "<table id=t><tr><td id=a>ab</td><td id=b>abcdef</td></tr>\
         <tr><td id=c>abcd</td><td>x</td></tr></table>",
    );
    assert_eq!(
        across(&result, &["a", "b", "c"]),
        [(0.0, 20.0), (20.0, 30.0), (0.0, 20.0)]
    );
    assert_eq!(rect(&result, "t").width, 50.0);
    assert_eq!(rect(&result, "c").y, 10.0);
}

#[test]
fn table_width_is_shared_and_cells_can_span() {
    let result = run(
        &format!("{BARE} table {{ width: 100px }} #fix {{ width: 20px }}"),
        "<table><tr><td id=fix>a</td><td id=rest>b</td></tr>\
         <tr><td id=wide colspan=2>c</td></tr>\
         <tr><td id=tall rowspan=2>d</td><td>e<br>f</td></tr><tr><td id=under>g</td></tr></table>",
    );
    assert_eq!(
        across(&result, &["fix", "rest", "wide"]),
        [(0.0, 20.0), (20.0, 80.0), (0.0, 100.0)]
    );
    assert_eq!(rect(&result, "tall").height, 30.0);
    assert_eq!(rect(&result, "under").x, 20.0);
}

#[test]
fn table_percentages_spacing_and_alignment() {
    let result = run(
        "body { width: 110px } table { width: 100%; border-spacing: 2px }
         td { padding: 0 } #p { width: 50% } #short { vertical-align: bottom }",
        "<table><tr><td id=p>a</td><td id=short>b</td><td>c<br>d<br>e</td></tr></table>",
    );
    // 102px are left for the columns once the four gaps are taken.
    assert_eq!(rect(&result, "p").width, 51.0);
    assert_eq!(rect(&result, "p").x, 2.0);
    assert_eq!(rect(&result, "short").height, 30.0);
    let mut lines = Vec::new();
    all_lines_ref(result.1.root.as_ref().unwrap(), &mut lines);
    let b = lines.iter().find(|l| l.runs[0].text == "b").unwrap();
    assert_eq!(b.rect.y, 22.0);
}

#[test]
fn stray_table_content_gets_rows_and_cells() {
    let result = run(
        &format!("{BARE} .t {{ display: table }} .c {{ display: table-cell }}"),
        "<div class=t><span class=c id=a>ab</span><span class=c id=b>cd</span></div>\
         <table id=empty></table>",
    );
    assert_eq!(across(&result, &["a", "b"]), [(0.0, 10.0), (10.0, 10.0)]);
    assert_eq!(rect(&result, "empty").height, 0.0);
}

/// The border boxes of the elements with these ids, as x, y, width and height.
fn boxes(result: &(Document, Layout), ids: &[&str]) -> Vec<(f32, f32, f32, f32)> {
    ids.iter()
        .map(|id| {
            let r = rect(result, id);
            (r.x, r.y, r.width, r.height)
        })
        .collect()
}

#[test]
fn grid_fractions_share_what_fixed_columns_leave() {
    let result = run(
        "body { width: 100px } #g { display: grid; grid-template-columns: 20px 1fr 3fr;
         column-gap: 4px; row-gap: 2px }",
        "<div id=g><div id=a>a</div><div id=b>b</div><div id=c>c</div><div id=d>d</div></div>",
    );
    assert_eq!(
        boxes(&result, &["a", "b", "c", "d"]),
        [
            (0.0, 0.0, 20.0, 10.0),
            (24.0, 0.0, 18.0, 10.0),
            (46.0, 0.0, 54.0, 10.0),
            (0.0, 12.0, 20.0, 10.0),
        ]
    );
    assert_eq!(rect(&result, "g").height, 22.0);
}

#[test]
fn grid_auto_fill_fits_as_many_columns_as_there_is_room_for() {
    let cells = "<div id=a></div><div id=b></div><div id=c></div><div id=d></div>";
    let grid = |repeat: &str| {
        run(
            &format!(
                "body {{ width: 100px }} #g {{ display: grid; gap: 5px;
                 grid-template-columns: repeat({repeat}, minmax(30px, 1fr)) }}
                 #g div {{ height: 10px }}"
            ),
            &format!("<div id=g>{cells}</div>"),
        )
    };
    assert_eq!(
        across(&grid("auto-fill"), &["a", "b", "c", "d"]),
        [(0.0, 30.0), (35.0, 30.0), (70.0, 30.0), (0.0, 30.0)]
    );
    // With one item, `auto-fit` gives it the columns nothing else wants.
    let one = |repeat: &str| {
        let result = run(
            &format!(
                "body {{ width: 100px }} #g {{ display: grid;
                 grid-template-columns: repeat({repeat}, minmax(30px, 1fr)) }}"
            ),
            "<div id=g><div id=a>x</div></div>",
        );
        rect(&result, "a").width.round()
    };
    assert_eq!((one("auto-fill"), one("auto-fit")), (33.0, 100.0));
}

#[test]
fn grid_areas_place_items_by_name() {
    let result = run(
        "body { width: 100px } #g { display: grid; grid-template-columns: 30px 1fr;
           grid-template-areas: 'head head' 'side main' 'foot foot'; }
         #h { grid-area: head } #s { grid-area: side } #m { grid-area: main }
         #f { grid-area: foot } #g div { height: 10px }",
        "<div id=g><div id=f></div><div id=m></div><div id=s></div><div id=h></div></div>",
    );
    assert_eq!(
        boxes(&result, &["h", "s", "m", "f"]),
        [
            (0.0, 0.0, 100.0, 10.0),
            (0.0, 10.0, 30.0, 10.0),
            (30.0, 10.0, 70.0, 10.0),
            (0.0, 20.0, 100.0, 10.0),
        ]
    );
}

#[test]
fn grid_template_shorthand_gives_areas_their_row_sizes() {
    let result = run(
        "body { width: 100px } #g { display: grid;
           grid-template: [top] 'a b' 20px 'c c' 30px / 40px 1fr }
         #a { grid-area: a } #c { grid-area: c }",
        "<div id=g><div id=a></div><div id=c></div></div>",
    );
    assert_eq!(
        boxes(&result, &["a", "c"]),
        [(0.0, 0.0, 40.0, 20.0), (0.0, 20.0, 100.0, 30.0)]
    );
}

#[test]
fn grid_lines_spans_and_automatic_placement_work_together() {
    let result = run(
        "body { width: 80px } #g { display: grid; grid-template-columns: repeat(4, 20px);
           grid-auto-rows: 10px }
         #full { grid-column: 1 / -1; grid-row: 2 } #wide { grid-column: span 3 }
         #last { grid-column-start: -2 }",
        "<div id=g><div id=full></div><div id=wide></div><div id=one></div>\
         <div id=next></div><div id=last></div></div>",
    );
    assert_eq!(
        boxes(&result, &["full", "wide", "one", "next", "last"]),
        [
            (0.0, 10.0, 80.0, 10.0),
            (0.0, 0.0, 60.0, 10.0),
            (60.0, 0.0, 20.0, 10.0),
            (0.0, 20.0, 20.0, 10.0),
            (60.0, 20.0, 20.0, 10.0),
        ]
    );
}

#[test]
fn grid_columns_can_follow_their_content() {
    let result = run(
        "body { width: 200px } #g { display: grid; grid-template-columns: max-content auto 1fr }",
        "<div id=g><div id=a>abcd</div><div id=b>ab cd</div><div id=c></div></div>",
    );
    assert_eq!(
        across(&result, &["a", "b", "c"]),
        [(0.0, 20.0), (20.0, 25.0), (45.0, 155.0)]
    );
    // Without a fraction, the automatic columns take up the slack.
    let result = run(
        "body { width: 100px } #g { display: grid; grid-template-columns: 20px auto }",
        "<div id=g><div></div><div id=b>x</div></div>",
    );
    assert_eq!(across(&result, &["b"]), [(20.0, 80.0)]);
}

#[test]
fn grid_fraction_rows_fill_a_minimum_height() {
    let result = run(
        "#g { display: grid; grid-template-rows: auto 1fr auto; min-height: 100px }",
        "<div id=g><div id=a>a</div><div id=b></div><div id=c>c</div></div>",
    );
    assert_eq!(
        ["a", "b", "c"].map(|id| {
            let r = rect(&result, id);
            (r.y, r.height)
        }),
        [(0.0, 10.0), (10.0, 80.0), (90.0, 10.0)]
    );
}

#[test]
fn grid_items_can_be_centered_and_flow_by_column() {
    let result = run(
        "body { width: 100px } #g { display: grid; height: 50px; place-items: center }",
        "<div id=g><div id=a>ab</div></div>",
    );
    assert_eq!(boxes(&result, &["a"]), [(45.0, 20.0, 10.0, 10.0)]);

    let result = run(
        "body { width: 100px } #g { display: inline-grid; grid-auto-flow: column;
           grid-template-rows: 10px 10px }",
        "<div id=g><div id=a>a</div><div id=b>b</div><div id=c>ccc</div></div>",
    );
    assert_eq!(
        boxes(&result, &["a", "b", "c"]),
        [
            (0.0, 0.0, 5.0, 10.0),
            (0.0, 10.0, 5.0, 10.0),
            (5.0, 0.0, 15.0, 10.0),
        ]
    );
    // An inline grid is only as wide as its columns.
    assert_eq!(rect(&result, "g").width, 20.0);
}

#[test]
fn grid_rows_keep_being_added_for_a_long_list() {
    let items = "<div></div>".repeat(3000) + "<div id=last></div>";
    let result = run(
        "#g { display: grid; grid-template-columns: 1fr 1fr 1fr } #g div { height: 10px }",
        &format!("<div id=g>{items}</div>"),
    );
    // The 3001st item opens the 1001st row.
    assert_eq!(rect(&result, "last").y, 10_000.0);
}

#[test]
fn grid_placement_stays_quick_when_a_page_fights_it() {
    let items = "<p></p>".repeat(5000);
    for css in [
        "grid-template-columns: repeat(1000, 1px)",
        "grid-template-columns: repeat(1000, 1px); grid-auto-flow: dense",
        "grid-auto-flow: column dense",
    ] {
        for placement in ["grid-row: 1", "grid-column: span 999", "grid-column: 7"] {
            run(
                &format!("#g {{ display: grid; {css} }} p {{ margin: 0; {placement} }}"),
                &format!("<div id=g>{items}</div>"),
            );
        }
    }
}

#[test]
fn a_grid_column_does_not_grow_for_what_can_scroll_or_be_cut_off() {
    let width = |child: &str| {
        let result = run(
            "body { width: 100px; margin: 0 } #g { display: grid }
             .wide { width: 300px; height: 1px }",
            &format!("<div id=g><div id=t>x</div>{child}</div>"),
        );
        rect(&result, "t").width
    };
    let wide = "<div class=wide></div>";
    assert_eq!(width(&format!("<div>{wide}</div>")), 300.0);
    for child in [
        format!("<div style='overflow: auto'>{wide}</div>"),
        format!("<div style='overflow: hidden'>{wide}</div>"),
        format!("<div style='min-width: 0'>{wide}</div>"),
        // An image that scales down needs no room of its own.
        "<div><img src=x width=300 height=10 style='display: block; max-width: 100%'></div>".into(),
        // A share of free space is nothing where there is none to share.
        format!("<div style='display: grid; grid-template-columns: minmax(0, 1fr)'>{wide}</div>"),
    ] {
        assert_eq!(width(&child), 100.0, "{child}");
    }
}

#[test]
fn children_of_a_box_without_one_join_the_grid_or_row_around_it() {
    let result = run(
        "body { width: 100px } p { margin: 0; height: 10px }
         #g { display: grid; grid-template-columns: 30px 1fr }
         #f { display: flex }
         .through { display: contents; margin: 50px; border: 9px solid; position: absolute }",
        "<div id=g><div class=through><p id=a></p><div class=through><p id=b></p></div></div></div>
         <div id=f><p id=c>ab</p><div class=through><p id=d>cd</p></div></div>",
    );
    assert_eq!(across(&result, &["a", "b"]), [(0.0, 30.0), (30.0, 70.0)]);
    assert_eq!(across(&result, &["c", "d"]), [(0.0, 10.0), (10.0, 10.0)]);
    assert_eq!(rect(&result, "f").y, 10.0);
}

#[test]
fn text_in_a_box_without_one_stays_in_the_line_around_it() {
    let result = run(
        ".through { display: contents; padding: 40px }
         .through::before { content: '<' } .through::after { content: '>' }
         #hidden { display: contents }",
        "<div>a <a href=x class=through>b</a> c<img id=hidden alt=picture></div>
         <ol><li>one</li><div class=through><li>two</li></div><li>three</li></ol>",
    );
    assert_eq!(text(&result)[0], "a <b> c");
    // A link with no box can still be clicked on.
    let mut lines = Vec::new();
    all_lines_ref(result.1.root.as_ref().unwrap(), &mut lines);
    let link = result.0.elements_by_tag("a").next();
    assert!(lines[0].runs.iter().any(|run| run.target == link));
    assert_eq!(markers(&result), ["1.", "2.", "3."]);
}

#[test]
fn the_root_element_always_has_a_box() {
    let result = run("html { display: contents }", "<p id=a>x</p>");
    assert_eq!(rect(&result, "a").width, 400.0);
}

#[test]
fn a_query_container_is_not_sized_by_what_is_in_it() {
    let result = run(
        "div { padding: 2px }
         #a { float: left; container-type: inline-size }
         #b { clear: left; container-type: size }
         #c { clear: left; container-type: inline-size }
         p { margin: 10px 0 }",
        "<div id=a><p>wide words</p></div><div id=b><p>tall</p></div>\
         <div id=c><p id=p>in</p></div>",
    );
    // Only the padding is asked for across.
    assert_eq!(rect(&result, "a").width, 4.0);
    // And down, for one whose height can be asked about too.
    assert_eq!(rect(&result, "b").height, 4.0);
    // An inline-size container still grows to its content, margins and all.
    assert_eq!(rect(&result, "c").height, 34.0);
    assert_eq!(rect(&result, "p").y - rect(&result, "c").y, 12.0);
    let sizes: Vec<(f32, f32)> = ["a", "b", "c"]
        .map(|id| result.1.containers[&result.0.element_by_id(id).unwrap()])
        .into();
    assert_eq!(sizes, [(0.0, 0.0), (396.0, 0.0), (396.0, 0.0)]);
}

#[test]
fn center_and_align_move_boxes_as_well_as_text() {
    let result = run(
        "div { width: 100px; height: 10px } center div { text-align: left }
         #wrap { width: auto; height: auto } #own { margin-left: 0 }
         #auto { margin: 0 auto } table { border-spacing: 0 } td { padding: 0; width: 50px }",
        "<center><div id=a></div><div id=own></div><div id=auto></div>
         <form><table id=t><tr><td>x</table></form></center>
         <div id=wrap align=right><div id=r></div></div>
         <div id=wrap2 style='text-align: center; width: auto'><div id=plain></div></div>",
    );
    assert_eq!(rect(&result, "a").x, 150.0);
    assert_eq!(rect(&result, "own").x, 150.0, "a zero margin is not auto");
    assert_eq!(rect(&result, "auto").x, 150.0);
    assert_eq!(rect(&result, "t").x, 175.0);
    assert_eq!(rect(&result, "r").x, 300.0);
    assert_eq!(
        rect(&result, "plain").x,
        0.0,
        "plain text-align moves no box"
    );
}

#[test]
fn a_table_grows_until_percentage_columns_can_be_met() {
    let result = run(
        "table { border-spacing: 0 } td { padding: 0 }",
        "<table id=t><tr><td width=25%>a<td id=mid>0123456789012345678901234567890123456789
         <td width=25% id=last>b</table>",
    );
    // The middle 200px are the half that the other two leave.
    assert_eq!(rect(&result, "t").width, 400.0);
    assert_eq!(rect(&result, "mid").width, 200.0);
    assert_eq!(rect(&result, "last").width, 100.0);
}

#[test]
fn grid_items_are_placed_by_named_lines() {
    let result = run(
        ".g { display: grid; grid-template-columns:
              [full-start] 50px [content-start] repeat(2, [col] 100px) [content-end]
              1fr [full-end] }
         .g > div { height: 10px }
         #a { grid-column: content } #b { grid-column: full }
         #c { grid-column: col } #d { grid-column: col / full-end }
         .h { display: grid; grid-template-columns: 100px 100px;
              grid-template-areas: 'side main' }
         #e { grid-column: main-start / main-end }",
        "<div class=g><div id=a></div><div id=b></div><div id=c></div><div id=d></div></div>
         <div class=h><div id=e></div></div>",
    );
    let across = |id| (rect(&result, id).x, rect(&result, id).width);
    assert_eq!(across("a"), (50.0, 200.0));
    assert_eq!(across("b"), (0.0, 400.0));
    assert_eq!(across("c"), (50.0, 100.0));
    assert_eq!(across("d"), (50.0, 350.0));
    assert_eq!(across("e"), (100.0, 100.0));
}
