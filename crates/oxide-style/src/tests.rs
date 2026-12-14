use super::*;

/// Styles `<body>` content with the given sheet and returns the style of the
/// element with id `t`.
fn style_of(css: &str, body: &str) -> ComputedStyle {
    style_with(css, body, &MediaContext::default())
}

fn style_with(css: &str, body: &str, media: &MediaContext) -> ComputedStyle {
    let doc = oxide_html::parse(&format!("<body>{body}"));
    let sheet = Stylesheet::parse(css);
    let tree = style_document(&doc, &[sheet], media);
    let target = doc.element_by_id("t").expect("an element with id t");
    (**tree.get(target).expect("the element is rendered")).clone()
}

const RED: Color = Color::rgb(255, 0, 0);
const BLUE: Color = Color::rgb(0, 0, 255);
const GREEN: Color = Color::rgb(0, 128, 0);

#[test]
fn specificity_then_order() {
    let body = "<div class=box><p id=t class=a>x</p></div>";
    assert_eq!(
        style_of("p { color: red } p { color: blue }", body).color,
        BLUE
    );
    assert_eq!(
        style_of(".a { color: red } p { color: blue }", body).color,
        RED
    );
    assert_eq!(
        style_of(".box > p { color: red } .a { color: blue }", body).color,
        RED
    );
    assert_eq!(
        style_of("#t { color: red } .box p.a { color: blue }", body).color,
        RED
    );
}

#[test]
fn nested_rules() {
    let body = "<div class=card><p id=t class='a b'>x</p></div>";
    let color = |css: &str| style_of(css, body).color;
    assert_eq!(color(".card { p { color: red } }"), RED);
    assert_eq!(color(".card { > .a { color: red } }"), RED);
    assert_eq!(color(".a { .card & { color: red } }"), RED);
    assert_eq!(color(".a { &.b { color: red } }"), RED);
    assert_eq!(color(".card { .a & { color: red } }"), Color::BLACK);
    // What follows a nested rule comes after it, and `&` alone ties with it.
    assert_eq!(color(".a { & { color: red } color: blue }"), BLUE);
    assert_eq!(color(".a { color: red; & { color: blue } }"), BLUE);
    // `&` counts as the most specific of its parents, the declarations after
    // a nested rule as whichever of them matched.
    assert_eq!(
        color("#no, p { & { color: red } } .a.b { color: blue }"),
        RED
    );
    assert_eq!(color("#no, p { & {} color: red } .a { color: blue }"), BLUE);
    // Group rules inside a style rule style what it selects.
    assert_eq!(color("p { @media (width > 1px) { color: red } }"), RED);
    assert_eq!(
        color(".card { @supports (top: 0) { p { color: red } } }"),
        RED
    );
    assert_eq!(color("p { @layer x { color: red } color: blue }"), BLUE);
    // With nothing around it, `&` is the root.
    assert_eq!(color("& p { color: red }"), RED);
    assert_eq!(
        generated(".a { &::after { content: 'y' } }", "<p id=t class=a>x</p>"),
        (None, Some("y".to_owned()))
    );
    assert_eq!(
        generated(
            ".a::after { @media all { content: 'y' } }",
            "<p id=t class=a>x</p>"
        ),
        (None, Some("y".to_owned()))
    );
}

/// The ids, in document order, of the elements a selector matches.
fn matched(selector: &str) -> String {
    let doc = oxide_html::parse(
        "<body><div id=a><p id=b class=x>1</p><p id=c>2</p>\
         <section id=d><span id=e class=y></span></section></div>\
         <div id=f><p id=g>3</p></div><h1 id=h></h1>",
    );
    let sheet = Stylesheet::parse(&format!("{selector} {{ top: 0 }}"));
    let [selector] = &sheet.rules[0].selectors[..] else {
        panic!("one selector");
    };
    let matcher = matching::Matcher::new(&doc);
    doc.descendants(doc.root())
        .filter(|&node| matcher.matches(node, selector))
        .filter_map(|node| doc.element(node)?.id())
        .collect()
}

#[test]
fn has_looks_down_and_along() {
    for (selector, ids) in [
        ("[id]:has(.x)", "a"),
        ("[id]:has(> .y)", "d"),
        ("[id]:has(.y)", "ad"),
        ("[id]:has(+ p)", "b"),
        ("[id]:has(+ div)", "a"),
        ("[id]:has(~ section)", "bc"),
        ("[id]:has(~ h1)", "af"),
        ("[id]:has(> p + p)", "a"),
        ("[id]:has(> .x ~ section > .y)", "a"),
        ("[id]:has(> section .y)", "a"),
        ("[id]:has(+ div p)", "a"),
        ("[id]:has(.x + p)", "a"),
        ("[id]:has(.y, > #g)", "adf"),
        ("[id]:has(.x):has(.y)", "a"),
        ("div:not(:has(.x))", "f"),
        ("p:has(*)", ""),
        // The whole argument is inside the element, save what `:is()` says.
        ("[id]:has(div p)", ""),
        ("[id]:has(:is(#a .y))", "ad"),
        // And it can stand anywhere in a selector.
        ("div:has(.x) > p", "bc"),
        ("div:has(> p) ~ h1", "h"),
    ] {
        assert_eq!(matched(selector), ids, "{selector}");
    }
}

#[test]
fn has_takes_part_in_the_cascade() {
    let body = "<div class=card><img><p id=t>x</p></div>";
    let color = |css: &str| style_of(css, body).color;
    assert_eq!(color(".card:has(> img) p { color: red }"), RED);
    assert_eq!(color(".card:has(> video) p { color: red }"), Color::BLACK);
    assert_eq!(color(":root:has(img) p { color: red }"), RED);
    assert_eq!(color(".card { &:has(img) p { color: red } }"), RED);
    // It counts as much as the most specific thing asked for.
    assert_eq!(
        color("div:has(img) p { color: red } .card p { color: blue }"),
        BLUE
    );
    assert_eq!(
        color("div:has(#no, img) p { color: red } .card.card p { color: blue }"),
        RED
    );
}

#[test]
fn the_container_shorthand() {
    let read = |css: &str| {
        let style = style_of(&format!("p {{ {css} }}"), "<p id=t>x</p>");
        let names = style.container_names.clone().unwrap_or_default().join(" ");
        (names, style.container_type)
    };
    for (css, names, kind) in [
        ("container: a / inline-size", "a", ContainerType::InlineSize),
        ("container: a b/size", "a b", ContainerType::Size),
        ("container: a", "a", ContainerType::Normal),
        ("container: none / size", "", ContainerType::Size),
        (
            "container-type: size; container: bad / wrong",
            "",
            ContainerType::Size,
        ),
        ("container-name: a b", "a b", ContainerType::Normal),
    ] {
        assert_eq!(read(css), (names.to_owned(), kind), "{css}");
    }
}

#[test]
fn important_and_inline() {
    let body = "<p id=t style='color: green'>x</p>";
    assert_eq!(style_of("#t { color: red }", body).color, GREEN);
    assert_eq!(style_of("p { color: red !important }", body).color, RED);
    let body = "<p id=t style='color: green !important'>x</p>";
    assert_eq!(style_of("p { color: red !important }", body).color, GREEN);
}

#[test]
fn inheritance_and_keywords() {
    let body = "<div style='color:red; border: 1px solid'><p id=t>x</p></div>";
    let style = style_of("", body);
    assert_eq!(style.color, RED);
    assert!(!style.border.top.visible);
    let style = style_of("p { border: inherit; color: initial }", body);
    assert!(style.border.top.visible);
    assert_eq!(style.color, Color::BLACK);
}

#[test]
fn units_resolve_against_font_sizes() {
    let body = "<div style='font-size:20px'><p id=t>x</p></div>";
    let style = style_of(
        "html { font-size: 10px } p { margin: 1em 2rem 10% auto; font-size: 150% }",
        body,
    );
    assert_eq!(style.font_size, 30.0);
    assert_eq!(style.margin.top, Some(Length::Px(30.0)));
    assert_eq!(style.margin.right, Some(Length::Px(20.0)));
    assert_eq!(style.margin.bottom, Some(Length::Percent(10.0)));
    assert_eq!(style.margin.left, None);
}

#[test]
fn shorthands() {
    let style = style_of(
        "p { padding: 1px 2px 3px; border-top: 2px dashed #00f; \
             font: italic bold 20px/1.5 'Fira Code', monospace; \
             background: url(x.png) no-repeat red }",
        "<p id=t>x</p>",
    );
    assert_eq!(style.padding.left, Length::Px(2.0));
    assert_eq!(style.padding.bottom, Length::Px(3.0));
    assert_eq!(style.border.top.width, 2.0);
    assert_eq!(style.border.top.color, Some(BLUE));
    assert!(style.border.top.visible && !style.border.left.visible);
    assert!(style.italic);
    assert_eq!(style.font_weight, 700);
    assert_eq!(style.font_size, 20.0);
    assert_eq!(style.line_height, LineHeight::Factor(1.5));
    assert_eq!(style.font_family, FontFamily::Monospace);
    assert_eq!(style.background, RED);
}

#[test]
fn colors() {
    for (value, expected) in [
        ("#f00", RED),
        ("#ff000080", Color { a: 128, ..RED }),
        ("rgb(255, 0, 0)", RED),
        ("rgb(100% 0% 0% / 50%)", Color { a: 128, ..RED }),
        ("hsl(240, 100%, 50%)", BLUE),
        ("RED", RED),
    ] {
        let style = style_of(&format!("p {{ color: {value} }}"), "<p id=t>x</p>");
        assert_eq!(style.color, expected, "{value}");
    }
}

#[test]
fn invalid_values_leave_earlier_ones_in_place() {
    let style = style_of(
        "p { color: red; color: nonsense; width: 10px; width: -5px; width: fit(1px) }",
        "<p id=t>x</p>",
    );
    assert_eq!(style.color, RED);
    assert_eq!(style.width, Some(Length::Px(10.0)));
}

#[test]
fn custom_properties() {
    let body = "<div style='--main: red'><p id=t>x</p></div>";
    assert_eq!(style_of("p { color: var(--main) }", body).color, RED);
    assert_eq!(
        style_of("p { color: var(--other, blue) }", body).color,
        BLUE
    );
    assert_eq!(
        style_of("p { --a: var(--b); --b: var(--a); color: var(--a) }", body).color,
        Color::BLACK
    );
    // Each level doubles the previous one; expansion must stop.
    let mut bomb = String::from("p { --a0: 1px 1px;");
    for i in 1..40 {
        bomb.push_str(&format!("--a{i}: var(--a{p}) var(--a{p});", p = i - 1));
    }
    bomb.push_str("margin: var(--a39) }");
    style_of(&bomb, body);
}

#[test]
fn presentational_hints_rank_below_author_rules() {
    let body = "<font id=t color=red>x</font>";
    assert_eq!(style_of("", body).color, RED);
    assert_eq!(style_of("font { color: blue }", body).color, BLUE);
}

#[test]
fn display_none_hides_the_subtree() {
    let doc = oxide_html::parse("<body><div hidden><p id=t>x</p></div>");
    let tree = style_document(&doc, &[], &MediaContext::default());
    assert!(tree.get(doc.element_by_id("t").unwrap()).is_none());
}

#[test]
fn media_queries_follow_the_viewport() {
    let css = "p { color: red } @media (max-width: 500px) { p { color: blue } }";
    let narrow = MediaContext {
        width: 400.0,
        ..MediaContext::default()
    };
    assert_eq!(style_of(css, "<p id=t>x</p>").color, RED);
    assert_eq!(style_with(css, "<p id=t>x</p>", &narrow).color, BLUE);
}

#[test]
fn decorations_accumulate() {
    let style = style_of("", "<u><s id=t>x</s></u>");
    assert!(style.decoration.underline && style.decoration.line_through);
}

#[test]
fn structural_selectors() {
    let body = "<ul><li>a</li><li id=t>b</li><li>c</li></ul>";
    for (selector, matched) in [
        ("li:nth-child(2)", true),
        ("li:nth-last-child(2)", true),
        ("li:first-child", false),
        ("li + li", true),
        ("li ~ li", true),
        ("ul > li:not(:first-child)", true),
        ("ol li", false),
        ("li:hover", false),
    ] {
        let css = format!("{selector} {{ color: red }}");
        let expected = if matched { RED } else { Color::BLACK };
        assert_eq!(style_of(&css, body).color, expected, "{selector}");
    }
}

#[test]
fn long_descendant_chains_do_not_backtrack_exponentially() {
    let css = format!("section {} p {{ color: red }}", "div ".repeat(20));
    let body = format!("{}<p id=t>x", "<div>".repeat(200));
    assert_eq!(style_of(&css, &body).color, Color::BLACK);
}

#[test]
fn tables_reset_text_styles_only_without_a_doctype() {
    let body = "<center><table><tr><td id=c>x</td></tr></table></center>";
    let align = |html: &str| {
        let doc = oxide_html::parse(html);
        let styles = style_document(&doc, &[], &MediaContext::default());
        styles
            .get(doc.element_by_id("c").unwrap())
            .unwrap()
            .text_align
    };
    assert_eq!(align(body), TextAlign::Left);
    assert_eq!(align(&format!("<!DOCTYPE html>{body}")), TextAlign::Center);
}

#[test]
fn calc_comes_down_to_pixels_where_it_can() {
    let media = MediaContext {
        width: 1000.0,
        height: 500.0,
        ..MediaContext::default()
    };
    let width = |value: &str| {
        let css = format!("html {{ font-size: 10px }} p {{ width: 7px; width: {value} }}");
        style_with(&css, "<p id=t>x</p>", &media).width
    };
    let px = |value| Some(Length::Px(value));
    assert_eq!(width("calc(10px + 2em * 3 - 4px / 2)"), px(68.0));
    assert_eq!(width("calc((1rem + 5px) * 2)"), px(30.0));
    assert_eq!(width("min(50vw, 400px)"), px(400.0));
    assert_eq!(width("max(1em, 3vh, 12px)"), px(15.0));
    assert_eq!(width("clamp(100px, 50vw, 300px)"), px(300.0));
    assert_eq!(width("calc(min(10px, 20px) + 1px)"), px(11.0));
    assert_eq!(width("calc(25% + 25%)"), Some(Length::Percent(50.0)));

    // Percentages are left for layout, which supplies the base.
    let at = |value: &str, base| width(value).expect("a width").resolve(base);
    assert_eq!(at("calc(100% - 40px)", 500.0), 460.0);
    assert_eq!(at("calc(-1 * (20px - 50%))", 500.0), 230.0);
    assert_eq!(at("min(100%, 600px)", 500.0), 500.0);
    assert_eq!(at("min(100%, 600px)", 900.0), 600.0);
    assert_eq!(at("max(50%, 300px)", 500.0), 300.0);
    assert_eq!(at("max(50%, 300px)", 900.0), 450.0);
    assert_eq!(at("clamp(200px, 50%, 400px)", 100.0), 200.0);
    assert_eq!(at("clamp(200px, 50%, 400px)", 600.0), 300.0);
    assert_eq!(at("clamp(200px, 50%, 400px)", 2000.0), 400.0);
    assert_eq!(at("calc(min(100%, 600px) - 20px)", 500.0), 480.0);
}

#[test]
fn calc_that_cannot_be_understood_is_ignored() {
    let deep = format!("calc({}1px{})", "(".repeat(100), ")".repeat(100));
    for value in [
        "calc()",
        "calc(1px +)",
        "calc(1px -2px)",
        "calc(1px * 2px)",
        "calc(1px / 0)",
        "calc(1px + 2)",
        "calc(2)",
        "calc(1px) 2px",
        "min(1px, 2)",
        "clamp(1px, 2px)",
        "calc(min(50%, 10px) + max(20%, 5px))",
        "nonsense(1px)",
        &deep,
    ] {
        let css = format!("p {{ width: 7px; width: {value} }}");
        let style = style_of(&css, "<p id=t>x</p>");
        assert_eq!(style.width, Some(Length::Px(7.0)), "{value}");
    }
}

#[test]
fn background_layers_from_the_shorthand_and_longhands() {
    let layers = |css: &str| {
        let style = style_of(&format!("#t {{ {css} }}"), "<p id=t>x</p>");
        let images = style.background_images.clone();
        let layers: Vec<_> = images.iter().flat_map(|b| b.layers()).collect();
        let owned: Vec<_> = layers
            .iter()
            .filter_map(|l| match l.image {
                BackgroundImage::Url(url) => Some((url.to_string(), l.position, l.size, l.repeat)),
                BackgroundImage::Gradient(_) => None,
            })
            .collect();
        (style.background, owned)
    };
    let percent = |x: f32, y: f32| [Length::Percent(x), Length::Percent(y)];
    let natural = BackgroundSize::Fixed([None; 2]);

    let (color, found) = layers("background: red url(a.png) no-repeat center / cover");
    assert_eq!(color, RED);
    assert_eq!(
        found,
        [(
            "a.png".to_owned(),
            percent(50.0, 50.0),
            BackgroundSize::Cover,
            [false, false]
        )]
    );

    let (color, found) =
        layers("background: url('a b.png') repeat-x, url(c.png) bottom right blue");
    assert_eq!(color, BLUE);
    assert_eq!(
        found,
        [
            (
                "a b.png".to_owned(),
                percent(0.0, 0.0),
                natural,
                [true, false]
            ),
            (
                "c.png".to_owned(),
                percent(100.0, 100.0),
                natural,
                [true, true]
            ),
        ]
    );

    // Longhands, with shorter lists repeating and negative sprite offsets.
    let (_, found) = layers(
        "background-image: url(a.png), linear-gradient(red, blue), url(b.png);
         background-position: -10px -20px; background-size: 30px auto, contain",
    );
    let at = [Length::Px(-10.0), Length::Px(-20.0)];
    let wide = BackgroundSize::Fixed([Some(Length::Px(30.0)), None]);
    assert_eq!(
        found,
        [
            ("a.png".to_owned(), at, wide, [true, true]),
            ("b.png".to_owned(), at, wide, [true, true]),
        ]
    );

    // A later shorthand resets everything, and a bad value changes nothing.
    let (color, found) = layers("background-image: url(a.png); background: #00f");
    assert_eq!((color, found.len()), (BLUE, 0));
    let (_, found) = layers("background-image: url(a.png); background-image: 3px");
    assert_eq!(found.len(), 1);
    let (_, found) = layers("background-image: url(a.png); background-image: none");
    assert!(found.is_empty());
}

#[test]
fn gradients_are_read() {
    let gradient = |value: &str| {
        let css = format!("#t {{ color: blue; background-image: {value} }}");
        let style = style_of(&css, "<p id=t>x</p>");
        let images = style.background_images.clone()?;
        let layer = images.layers().next()?;
        match layer.image {
            BackgroundImage::Gradient(gradient) => Some((**gradient).clone()),
            BackgroundImage::Url(_) => None,
        }
    };
    let px = |v| Some(Length::Px(v));

    let plain = gradient("linear-gradient(red, currentColor)").unwrap();
    assert_eq!(
        plain.shape,
        GradientShape::Linear(Direction::Toward(0.0, 1.0))
    );
    assert_eq!(
        plain.stops,
        [Stop::Color(RED, None), Stop::Color(BLUE, None)]
    );
    assert!(!plain.repeating);

    let striped = gradient("repeating-linear-gradient(to top left, red 0 10px, 15px, blue 20px)");
    let striped = striped.unwrap();
    assert_eq!(
        striped.shape,
        GradientShape::Linear(Direction::Toward(-1.0, -1.0))
    );
    assert_eq!(
        striped.stops,
        [
            Stop::Color(RED, px(0.0)),
            Stop::Color(RED, px(10.0)),
            Stop::Hint(Length::Px(15.0)),
            Stop::Color(BLUE, px(20.0)),
        ]
    );
    assert!(striped.repeating);

    let turned = gradient("linear-gradient(0.25turn, red, blue)").unwrap();
    let GradientShape::Linear(Direction::Angle(angle)) = turned.shape else {
        panic!("an angle");
    };
    assert!((angle - std::f32::consts::FRAC_PI_2).abs() < 1e-6);

    let round = gradient("radial-gradient(circle closest-side at left 10px top, red, blue)");
    assert_eq!(
        round.unwrap().shape,
        GradientShape::Radial {
            circle: true,
            extent: Extent::ClosestSide,
            center: [Length::Px(10.0), Length::Percent(0.0)],
        }
    );

    for bad in [
        "linear-gradient(red)",
        "linear-gradient(red, 10px, 20px, blue)",
        "linear-gradient(10px, red, blue)",
        "linear-gradient(to nowhere, red, blue)",
        "radial-gradient(circle 1px 2px 3px, red, blue)",
        "conic-gradient(red, blue)",
    ] {
        assert_eq!(gradient(bad), None, "{bad}");
    }
}

#[test]
fn appearance_none_is_noted_and_not_inherited() {
    let body = "<div style='appearance: none; text-indent: 2em'><p id=t>x</p></div>";
    let style = style_of("", body);
    assert!(!style.plain);
    assert_eq!(style.text_indent, Length::Px(32.0));
    let style = style_of("p { -webkit-appearance: none }", body);
    assert!(style.plain);
}

/// The text added before and after the element with id `t`.
fn generated(css: &str, body: &str) -> (Option<String>, Option<String>) {
    let doc = oxide_html::parse(&format!("<!DOCTYPE html><body>{body}"));
    let sheet = Stylesheet::parse(css);
    let tree = style_document(&doc, &[sheet], &MediaContext::default());
    let target = doc.element_by_id("t").expect("an element with id t");
    let text = |which| tree.generated(target, which).map(|g| g.text.clone());
    (text(PseudoElement::Before), text(PseudoElement::After))
}

#[test]
fn content_makes_generated_boxes() {
    let some = |s: &str| Some(s.to_owned());
    let body = "<p id=t data-n=7>x</p>";
    assert_eq!(
        generated("p::before { content: 'No. ' attr(data-n) ': ' }", body),
        (some("No. 7: "), None)
    );
    // Empty content still makes a box; no content, `none` and `display: none`
    // do not.
    assert_eq!(
        generated("p::after { content: '' }", body),
        (None, some(""))
    );
    for css in [
        "p::after { color: red }",
        "p::after { content: 'a' } p::after { content: none }",
        "p::after { content: 'a'; display: none }",
        "p::after { content: counter(n) }",
        "p::after { content: url(a.png) }",
    ] {
        assert_eq!(generated(css, body), (None, None), "{css}");
    }
    // An invalid declaration leaves the one before it.
    assert_eq!(
        generated("p::after { content: 'a'; content: nonsense() }", body),
        (None, some("a"))
    );
    assert_eq!(
        generated(
            "p { --mark: '*' } p::after { content: var(--mark) / 'star' }",
            body
        ),
        (None, some("*"))
    );
    // Glyphs from icon fonts, which are not loaded, are left out.
    assert_eq!(
        generated("p::before { content: '\\f101' }", body),
        (some(""), None)
    );
    assert_eq!(
        generated("", "<q id=t>x</q>"),
        (some("\u{201C}"), some("\u{201D}"))
    );
}

#[test]
fn a_generated_box_inherits_from_its_element() {
    let doc = oxide_html::parse("<body><p id=t>x</p>");
    let sheet = Stylesheet::parse(
        "p { color: red; margin: 5px } p::after { content: 'y'; font-weight: bold }",
    );
    let tree = style_document(&doc, &[sheet], &MediaContext::default());
    let node = doc.element_by_id("t").unwrap();
    let after = &tree.generated(node, PseudoElement::After).unwrap().style;
    assert_eq!((after.color, after.font_weight), (RED, 700));
    assert_eq!(after.margin.top, Some(Length::ZERO));
    // The element itself is not touched by its pseudo-element's rule.
    assert_eq!(tree.get(node).unwrap().font_weight, 400);
}

/// Where the transform of `css` puts a 200 by 100 box.
fn moved(css: &str) -> Option<(f32, f32)> {
    let style = style_of(&format!("p {{ {css} }}"), "<p id=t>x</p>");
    style.transform.map(|t| {
        let (x, y) = t.offset(200.0, 100.0);
        // Round away the error in turning.
        ((x * 100.0).round() / 100.0, (y * 100.0).round() / 100.0)
    })
}

#[test]
fn transforms_move_boxes() {
    for (css, expected) in [
        ("transform: translate(10px, 20px)", (10.0, 20.0)),
        ("transform: translate(-50%, -50%)", (-100.0, -50.0)),
        (
            "transform: translateX(calc(0px - 100% - 8px))",
            (-208.0, 0.0),
        ),
        ("transform: translateY(50%) translateX(1px)", (1.0, 50.0)),
        ("transform: translate3d(1px, 2px, 3px)", (1.0, 2.0)),
        ("transform: matrix(1, 0, 0, 1, 5, 6)", (5.0, 6.0)),
        // What comes after turning or scaling is turned or scaled.
        ("transform: scale(2) translate(10px)", (20.0, 0.0)),
        ("transform: rotate(90deg) translate(10px)", (0.0, 10.0)),
        ("transform: translate(10px) scale(2)", (10.0, 0.0)),
        ("translate: -50% 4px", (-100.0, 4.0)),
        ("translate: 5px; transform: translateX(1px)", (6.0, 0.0)),
        ("--x: 3px; transform: translate(var(--x))", (3.0, 0.0)),
        // It is still transformed, though it does not move.
        ("transform: skew(3deg) translateZ(0)", (0.0, 0.0)),
    ] {
        match moved(css) {
            Some(at) => assert_eq!(at, expected, "{css}"),
            // Nothing left that matters.
            None => assert_eq!(expected, (0.0, 0.0), "{css}"),
        }
    }
    // A value that cannot be read leaves the one before.
    assert_eq!(
        moved("transform: translate(1px); transform: wobble(2)"),
        Some((1.0, 0.0))
    );
    assert_eq!(moved("transform: translate(1px); transform: none"), None);
    assert_eq!(moved("color: red"), None);
}

#[test]
fn a_box_scaled_to_nothing_is_hidden() {
    let hidden = |css: &str| style_of(&format!("p {{ {css} }}"), "<p id=t>x</p>").transparent;
    for css in ["transform: scale(0)", "transform: scaleX(0)", "scale: 0"] {
        assert!(hidden(css), "{css}");
    }
    assert!(!hidden("transform: scale(0.5)"));
    assert!(!hidden("transform: scale(0); transform: none"));
}

#[test]
fn layers_decide_before_specificity() {
    let color = |css: &str| {
        let style = style_of(css, "<p id=t>x</p>");
        (style.color.r, style.color.g, style.color.b)
    };
    let (red, lime, blue) = ((255, 0, 0), (0, 255, 0), (0, 0, 255));
    // What is in no layer beats what is in one.
    assert_eq!(
        color("p { color: red } @layer x { #t { color: blue } }"),
        red
    );
    // A later layer beats an earlier one, however the order was set.
    assert_eq!(
        color("@layer x { #t { color: red } } @layer y { p { color: blue } }"),
        blue
    );
    assert_eq!(
        color("@layer y, x; @layer x { p { color: red } } @layer y { #t { color: blue } }"),
        red
    );
    // A layer's own rules beat those of the layers inside it.
    assert_eq!(
        color("@layer x { @layer y { #t { color: red } } p { color: blue } }"),
        blue
    );
    // For what is important it is all the other way round.
    assert_eq!(
        color(
            "p { color: red !important }
             @layer x { p { color: lime !important } }
             @layer y { p { color: blue !important } }"
        ),
        lime
    );
}

#[test]
fn supports_asks_what_is_understood() {
    let applies = |condition: &str| {
        let css = format!("@supports {condition} {{ p {{ color: red }} }}");
        style_of(&css, "<p id=t>x</p>").color.r == 255
    };
    for yes in [
        "(display: flex)",
        "(display: grid) and (color: red)",
        "(anchor-name: --a) or (width: 10px)",
        "not (anchor-name: --a)",
        "(--anything: 1)",
        "selector(a > b)",
        "(width: var(--w))",
        "(margin: 1px 2px)",
    ] {
        assert!(applies(yes), "{yes}");
    }
    for no in [
        "(display: sideways)",
        "(anchor-name: --a)",
        "(width: wide)",
        "selector(a:popover-open(x))",
        "not (display: block)",
        "nonsense",
    ] {
        assert!(!applies(no), "{no}");
    }
}

#[test]
fn logical_properties_name_the_physical_sides() {
    let px = Length::Px;
    let style = style_of(
        "p { margin-inline: 1px 2px; margin-block-end: 3px; padding-block: 4px;
             inline-size: 50px; max-block-size: 60px; inset-inline-start: 7px;
             border-inline-start: 2px solid red; border-block-width: 5px;
             border-block-style: solid }",
        "<p id=t>x</p>",
    );
    assert_eq!(
        (style.margin.left, style.margin.right, style.margin.bottom),
        (Some(px(1.0)), Some(px(2.0)), Some(px(3.0)))
    );
    assert_eq!(
        (style.padding.top, style.padding.bottom),
        (px(4.0), px(4.0))
    );
    assert_eq!(
        (style.width, style.max_height),
        (Some(px(50.0)), Some(px(60.0)))
    );
    assert_eq!(style.offsets.left, Some(px(7.0)));
    let width = style.border_width();
    assert_eq!((width.left, width.top, width.bottom), (2.0, 5.0, 5.0));
    // The later of a logical and a physical declaration wins.
    let style = style_of(
        "p { margin-left: 1px; margin-inline-start: 2px; margin-inline-end: 3px; margin-right: 4px }",
        "<p id=t>x</p>",
    );
    assert_eq!(
        (style.margin.left, style.margin.right),
        (Some(px(2.0)), Some(px(4.0)))
    );
}

#[test]
fn selector_lists_in_pseudo_classes_take_combinators() {
    let red = |selector: &str| {
        let css = format!("{selector} {{ color: red }}");
        let body = "<div class=a><ul><li class=b><span id=t>x</span></li></ul></div>";
        style_of(&css, body).color == RED
    };
    for yes in [
        ":is(.a > ul) span",
        ":where(.a ul, ol) :where(li > span)",
        "span:not(.b span.c)",
        "span:not(ol > li span)",
        "li :is(span:not(:where(.a > span)))",
    ] {
        assert!(red(yes), "{yes}");
    }
    for no in [
        ":is(.a > li) span",
        "span:not(.a span)",
        ":where(ol) span",
        ":is() span",
    ] {
        assert!(!red(no), "{no}");
    }
}
