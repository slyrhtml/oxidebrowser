//! Malformed markup, styles and images must not panic or overflow the stack.

use std::sync::Arc;

use oxide_css::Stylesheet;
use oxide_engine::{
    Bitmap, Effect, Engine, Font, Key, MediaContext, Page, ScrollOffsets, TextMeasurer, Url,
};
use oxide_fuzz::{Random, run};

const HTML: &[&str] = &[
    "<div>",
    "</div>",
    "<p>",
    "</p>",
    "<span style='",
    "'>",
    "<a href=x>",
    "</a>",
    "<table>",
    "<tr>",
    "<td colspan=3 rowspan=0>",
    "</table>",
    "<caption>",
    "<ul><li>",
    "<ol start=-9>",
    "<img src=a.png width=1e9>",
    "<img alt=x srcset=', ,'>",
    "<form action=?>",
    "</form>",
    "<input>",
    "<input type=checkbox>",
    "<input type=radio name=r>",
    "<textarea>",
    "</textarea>",
    "<select><option>",
    "</select>",
    "<button>",
    "<label for=a>",
    "<label>",
    "<fieldset disabled>",
    "<details>",
    "<details open>",
    "</details>",
    "<summary>",
    "</summary>",
    "<br>",
    "<pre>",
    "<style>",
    "</style>",
    "<!--",
    "-->",
    "<!DOCTYPE html>",
    "&#x110000;",
    "&amp",
    "<![CDATA[",
    "<script>",
    "id=a ",
    "\"",
    "'",
    "=",
    "<",
    ">",
    "/",
    " ",
    "\n",
    "\t",
    "\0",
    "é",
    "漢字",
    "\u{202e}",
    "word ",
    "<svg viewBox='0 0 9 9'>",
    "<svg width=1e9 height=0>",
    "</svg>",
    "<g transform='scale(1e30) rotate(9'>",
    "<path d='M0 0 ",
    "a1 1 0 011 1 ",
    "C1e38 -1e38 0 0 5 5z ",
    "<use href=#a x=-1e30/>",
    "<symbol id=a viewBox='0 0 1 0'>",
    "<circle id=a r=1e20 fill=url(#a) stroke=red stroke-width=1e9 />",
    "<rect width=50% height=1e30 rx=9 />",
    "<linearGradient id=a href=#a><stop offset=2 /><stop offset=-1 />",
    "stroke-dasharray='1e-9 0' ",
];

const CSS: &[&str] = &[
    "display: grid;",
    "display: inline-grid;",
    "grid-template-columns: ",
    "grid-template-rows: ",
    "grid-template-areas: ",
    "grid-template: ",
    "grid-area: ",
    "grid-column: ",
    "grid-row: ",
    "grid-auto-flow: column dense;",
    "grid-auto-rows: ",
    "repeat(",
    "repeat(auto-fill, ",
    "repeat(auto-fit, ",
    "repeat(999999, ",
    "minmax(",
    "fit-content(",
    "1fr ",
    "span ",
    " / ",
    "-999999",
    "'a b' ",
    "[line] ",
    "*",
    "div",
    ".a",
    "#a",
    ":not(",
    ":nth-child(2n+",
    "[x^=",
    "{",
    "}",
    ";",
    ":",
    "(",
    ")",
    ",",
    " > ",
    " ~ ",
    "@media (min-width: ",
    "@media (width >= ",
    "@media (1px < width <= ",
    "@supports ",
    "@supports selector(",
    "@layer a.b {",
    "@layer a, b;",
    "& ",
    "& > &",
    "@container (width > ",
    "@container a (height < ",
    "container-type: inline-size;",
    "container: a / size;",
    ":has(",
    ":has(~ ",
    ":has(+ ",
    ".a {",
    "not ",
    " and ",
    " or ",
    ":is(",
    ":where(",
    ":host",
    "margin-inline: ",
    "border-block: ",
    "inset-inline-start: ",
    "inline-size: ",
    "max-width: 100%;",
    "overflow: hidden;",
    "display: flex;",
    "display: grid;",
    "display: table;",
    "display: table-cell;",
    "display: inline-block;",
    "display: none;",
    "display: contents;",
    "position: absolute;",
    "position: fixed;",
    "position: relative;",
    "float: left;",
    "float: right;",
    "clear: both;",
    "overflow: scroll;",
    "width: ",
    "height: ",
    "min-width: ",
    "max-height: ",
    "margin: ",
    "padding: ",
    "border: ",
    "font-size: ",
    "line-height: ",
    "top: ",
    "left: ",
    "z-index: ",
    "flex: ",
    "gap: ",
    "flex-wrap: wrap;",
    "flex-direction: column-reverse;",
    "white-space: pre;",
    "border-collapse: collapse;",
    "border-spacing: ",
    "background: ",
    "background-image: ",
    "background-position: ",
    "background-size: ",
    "background-repeat: ",
    "url(a.png) ",
    "url('b.png') ",
    "url(",
    "linear-gradient(",
    "radial-gradient(",
    "repeating-linear-gradient(",
    "repeating-radial-gradient(",
    "::before {",
    "::after {",
    "content: ''",
    "content:",
    "attr(",
    "open-quote",
    "counter(",
    "text-indent:",
    "transform:",
    "translate(",
    "translate:",
    "scale(0) ",
    "rotate(",
    "matrix(",
    "-50%, ",
    "1e38px",
    "-9999px",
    "appearance: none",
    "transparent",
    "border-width:",
    "45deg, ",
    "to right top, ",
    "circle closest-corner at ",
    "red 0 1px, ",
    "blue ",
    "transparent ",
    "0.0001px",
    "border-radius: ",
    "cover ",
    "contain ",
    "right ",
    "bottom ",
    "center ",
    "no-repeat ",
    "box-sizing: border-box;",
    "auto",
    "inherit",
    "var(--a)",
    "--a: var(--a)",
    "calc(",
    "min(",
    "clamp(",
    " + ",
    " * ",
    " / ",
    "1px",
    "50%",
    "-1",
    "0",
    "100%",
    "1e40px",
    "-1e40em",
    "999999999",
    "100vw",
    "NaN",
    "inf",
    "\\",
    "'",
    "\"",
    "/*",
    "*/",
    "!important",
];

/// Each character is half its size wide, as real text roughly is.
struct Measure;

impl TextMeasurer for Measure {
    fn width(&mut self, text: &str, font: Font) -> f32 {
        font.size * 0.5 * text.chars().count() as f32
    }
}

fn text(random: &mut Random, words: &[&str], length: usize) -> String {
    (0..random.below(length))
        .map(|_| *random.pick(words))
        .collect()
}

/// Lays the page out and then pokes at it as a user would.
fn exercise(random: &mut Random, mut page: Page) {
    let viewport = *random.pick(&[1.0, 40.0, 320.0, 800.0, 100_000.0]);
    let media = MediaContext {
        width: viewport,
        height: viewport,
        ..MediaContext::default()
    };
    let rendered = page.render(&media, &mut Measure);
    // Pretend the background images arrived, in awkward sizes.
    let asked = page.request_backgrounds(&rendered.backgrounds_wanted);
    let arrived = asked
        .into_iter()
        .map(|url| {
            let natural = *random.pick(&[(0, 0), (1, 1), (7, 4096), (u32::MAX, 1), (640, 480)]);
            (url, Arc::new(Bitmap::new(1, 1, natural, vec![0; 4])))
        })
        .collect();
    page.add_backgrounds(arrived);
    let rendered = page.render(&media, &mut Measure);
    let offsets = ScrollOffsets::new();
    rendered.target_at([5.0, 5.0], [0.0, 0.0], [viewport, viewport], &offsets);
    for _ in 0..12 {
        let effect = match random.below(5) {
            0 => page.focus_next(&rendered, random.chance(2)),
            1 => page.type_text(random.pick::<&str>(HTML)),
            2 => page.key(*random.pick(&[
                Key::Backspace,
                Key::Delete,
                Key::Left,
                Key::Right,
                Key::Up,
                Key::Down,
                Key::Home,
                Key::End,
                Key::Enter,
                Key::Space,
                Key::Escape,
            ])),
            3 => {
                let nodes: Vec<_> = page
                    .document()
                    .descendants(page.document().root())
                    .collect();
                match nodes.get(random.below(nodes.len())) {
                    Some(&node) => page.click(node),
                    None => Effect::None,
                }
            }
            _ => Effect::None,
        };
        if let Effect::Choose {
            select, options, ..
        } = effect
            && let Some((option, _)) = options.get(random.below(options.len()))
        {
            page.choose(select, *option);
        }
    }
    page.render(&media, &mut Measure);
}

/// Deep documents recurse, so this runs with the stack the layout thread has.
fn on_a_big_stack(test: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(test)
        .expect("a thread");
    if let Err(panic) = thread.join() {
        std::panic::resume_unwind(panic);
    }
}

fn url() -> Url {
    Url::parse("https://example.com/").expect("an address")
}

#[test]
fn damaged_pages_load_lay_out_and_take_input() {
    let fixtures = [
        include_str!("../../fixtures/backgrounds.html"),
        include_str!("../../fixtures/forms.html"),
        include_str!("../../fixtures/generated.html"),
        include_str!("../../fixtures/transforms.html"),
        include_str!("../../fixtures/svg.html"),
        include_str!("../../fixtures/gradients.html"),
        include_str!("../../fixtures/grid.html"),
        include_str!("../../fixtures/tables.html"),
        include_str!("../../fixtures/flex.html"),
        include_str!("../../fixtures/floats.html"),
        include_str!("../../fixtures/positioning.html"),
    ];
    on_a_big_stack(move || {
        run("damaged pages", 60, |random| {
            let mut source = random.pick(&fixtures).as_bytes().to_vec();
            for _ in 0..random.below(8) {
                random.mutate(&mut source, HTML);
            }
            let (source, _) = oxide_html::decode(&source, None);
            exercise(random, Page::from_html(url(), &source));
        });
    });
}

#[test]
fn nonsense_markup_and_styles_do_the_same() {
    on_a_big_stack(|| {
        run("nonsense", 150, |random| {
            let mut source = String::new();
            for _ in 0..random.below(12) {
                source.push_str("<style>");
                for _ in 0..random.below(6) {
                    source.push_str(
                        random.pick::<&str>(&["*", "div", "td", "p", "span", "input", ".a"]),
                    );
                    source.push('{');
                    source.push_str(&text(random, CSS, 24));
                    source.push('}');
                }
                source.push_str("</style>");
                source.push_str(&text(random, HTML, 60));
            }
            exercise(random, Page::from_html(url(), &source));
        });
    });
}

#[test]
fn deep_nesting_of_one_thing_finishes() {
    let openers = [
        "<div>",
        "<span>",
        "<div style='display:flex'>",
        "<div style='display:grid'>",
        "<div style='display:inline-grid;grid-template-columns:auto 1fr'>",
        "<table><tr><td>",
        "<div style='float:left'>",
        "<div style='position:absolute'>",
        "<span style='display:inline-block'>",
        "<ul><li>",
        "<button>",
        "<label>",
        "<details open><summary>",
    ];
    on_a_big_stack(move || {
        for opener in openers {
            let started = std::time::Instant::now();
            eprintln!("nesting {opener}");
            let source = format!("{}text <input> more", opener.repeat(400));
            exercise(&mut Random::new(7), Page::from_html(url(), &source));
            eprintln!("  took {:?}", started.elapsed());
        }
    });
}

#[test]
fn any_bytes_decode_in_any_charset() {
    let charsets = [
        None,
        Some("utf-8"),
        Some("utf-16le"),
        Some("utf-16be"),
        Some("shift_jis"),
        Some("gb18030"),
        Some("iso-2022-jp"),
        Some("x-user-defined"),
        Some("nonsense"),
    ];
    run("decoding", 500, |random| {
        let mut bytes: Vec<u8> = (0..random.below(300))
            .map(|_| random.number() as u8)
            .collect();
        random.mutate(
            &mut bytes,
            &[
                "<meta charset=utf-16>",
                "<meta charset=",
                "\u{feff}",
                "\x1b$B",
            ],
        );
        let (decoded, _) = oxide_html::decode(&bytes, *random.pick(&charsets));
        oxide_html::parse(&decoded);
    });
}

#[test]
fn damaged_stylesheets_parse() {
    run("stylesheets", 500, |random| {
        let mut source = text(random, CSS, 200).into_bytes();
        random.mutate(&mut source, CSS);
        Stylesheet::parse(&String::from_utf8_lossy(&source));
    });
}

#[test]
fn damaged_images_are_dropped_quietly() {
    let images: [&[u8]; 2] = [
        include_bytes!("../../fixtures/landscape.png"),
        include_bytes!("../../fixtures/ring.png"),
    ];
    let engine = Engine::new();
    run("images", 60, |random| {
        let mut bytes = random.pick(&images).to_vec();
        random.mutate(
            &mut bytes,
            &["IHDR", "IDAT", "IEND", "eXIf", "\x7f\x7f\x7f\x7f"],
        );
        let data: String = bytes.iter().map(|b| format!("%{b:02x}")).collect();
        let page = Page::from_html(url(), &format!("<img src='data:image/png,{data}'>"));
        engine.load_images(&url(), &page.image_requests(), &|| false);
    });
}

#[test]
fn damaged_vector_pictures_are_drawn_or_dropped() {
    let picture = include_str!("../../fixtures/logo.svg");
    on_a_big_stack(move || {
        run("vector pictures", 150, |random| {
            let mut bytes = picture.as_bytes().to_vec();
            if random.chance(3) {
                bytes = format!("<svg viewBox='0 0 40 40'>{}", text(random, HTML, 80)).into_bytes();
            }
            for _ in 0..random.below(8) {
                random.mutate(&mut bytes, HTML);
            }
            let data: String = bytes.iter().map(|b| format!("%{b:02x}")).collect();
            let source = format!(
                "<img src='data:image/svg+xml,{data}' width=64>{}",
                String::from_utf8_lossy(&bytes)
            );
            let mut page = Page::from_html(url(), &source);
            let engine = Engine::new();
            page.add_images(engine.load_images(&url(), &page.image_requests(), &|| false));
            exercise(random, page);
        });
    });
}
