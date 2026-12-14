//! Scripts doing anything at all to a page must not break the engine.

use oxide_engine::{Font, Key, MediaContext, NodeId, Page, TextMeasurer, Url};
use oxide_fuzz::{Random, run};

const PAGE: &str = "<!doctype html><title>t</title><style>p{color:red}</style>
    <body id=b><div id=a class='x y' style='width: 50%'><p id=c>one <b>two</b></p><!--note--></div>
    <form id=f><input id=i value=v><input type=checkbox><input type=radio name=r>
    <select><option>1</option></select><textarea>t</textarea><button>go</button></form>
    <label for=i>l</label><a href=/x>link</a><table><tr><td>d</td></tr></table>";

/// Ways to name a node, some of which name none.
const NODES: &[&str] = &[
    "document",
    "document.body",
    "document.documentElement",
    "document.head",
    "window",
    "document.getElementById('a')",
    "document.getElementById('b')",
    "document.getElementById('c')",
    "document.getElementById('f')",
    "document.getElementById('i')",
    "kept",
    "other",
    "this",
    "null",
    "{}",
    "document.createElement('div')",
    "document.createElement('style')",
    "document.createTextNode('t')",
    "document.createComment('c')",
];

const VALUES: &[&str] = &[
    "''",
    "'x'",
    "'a b'",
    "'div'",
    "'p > *'",
    "'['",
    "'::before'",
    "'class'",
    "'style'",
    "'onclick'",
    "'value'",
    "'<p onclick=x()><b>'",
    "'</div></body><script>throw 1</script>'",
    "'<table><td><svg><p>'",
    "'a: \"b;c\"; d'",
    "'display: none'",
    "0",
    "-1",
    "1e9",
    "NaN",
    "null",
    "undefined",
    "true",
    "false",
    "kept",
];

const METHODS: &[&str] = &[
    "appendChild",
    "insertBefore",
    "removeChild",
    "replaceChild",
    "remove",
    "append",
    "prepend",
    "replaceChildren",
    "cloneNode",
    "contains",
    "hasChildNodes",
    "querySelector",
    "querySelectorAll",
    "getElementsByTagName",
    "getElementsByClassName",
    "getElementById",
    "createElement",
    "getAttribute",
    "setAttribute",
    "removeAttribute",
    "toggleAttribute",
    "matches",
    "closest",
    "click",
    "addEventListener",
    "removeEventListener",
    "dispatchEvent",
];

const PROPERTIES: &[&str] = &[
    "textContent",
    "innerHTML",
    "outerHTML",
    "data",
    "parentNode",
    "firstChild",
    "lastChild",
    "nextSibling",
    "previousElementSibling",
    "childNodes",
    "children",
    "nodeName",
    "tagName",
    "isConnected",
    "id",
    "className",
    "classList",
    "dataset",
    "style",
    "value",
    "checked",
    "disabled",
    "hidden",
    "title",
    "body",
    "onclick",
];

fn call(random: &mut Random) -> String {
    let node = *random.pick(NODES);
    let value = |random: &mut Random| match random.chance(3) {
        true => *random.pick(NODES),
        false => *random.pick(VALUES),
    };
    match random.below(8) {
        0 => format!("kept = {node}.{};", random.pick(PROPERTIES)),
        1 => format!("{node}.{} = {};", random.pick(PROPERTIES), value(random)),
        2 => format!("other = {node}.cloneNode(true);"),
        3 => format!("{node}.appendChild({});", random.pick(NODES)),
        4 => format!("{node}.classList.toggle({});", value(random)),
        5 => format!(
            "{node}.style.setProperty({}, {});",
            value(random),
            value(random)
        ),
        6 => format!("{node}.addEventListener('click', function () {{ this.remove(); }});"),
        _ => {
            let method = random.pick(METHODS);
            let first = value(random);
            let second = value(random);
            format!("kept = {node}.{method}({first}, {second});")
        }
    }
}

fn script(random: &mut Random, calls: usize) -> String {
    (0..random.below(calls) + 1)
        .map(|_| format!("try {{ {} }} catch (e) {{}}\n", call(random)))
        .collect()
}

struct Fixed;

impl TextMeasurer for Fixed {
    fn width(&mut self, text: &str, font: Font) -> f32 {
        text.len() as f32 * font.size / 2.0
    }
}

fn use_page(random: &mut Random, page: &mut Page) {
    let media = MediaContext {
        width: 400.0,
        height: 300.0,
        ..Default::default()
    };
    let rendered = page.render(&media, &mut Fixed);
    let offsets = Default::default();
    for _ in 0..6 {
        let point = [random.below(400) as f32, random.below(300) as f32];
        let node = rendered.node_at(point, [0.0; 2], [400.0, 300.0], &offsets);
        page.click_event(node);
        let nodes: Vec<NodeId> = page
            .document()
            .descendants(page.document().root())
            .collect();
        if !nodes.is_empty() {
            let node = *random.pick(&nodes);
            page.click(node);
            page.type_text("z");
            page.key(*random.pick(&[Key::Enter, Key::Space, Key::Backspace, Key::Down]));
        }
        page.run_timers();
    }
    page.blur();
    page.render(&media, &mut Fixed);
}

#[test]
fn scripts_cannot_break_the_page() {
    run("page scripts", 150, |random: &mut Random| {
        let source = format!(
            "{PAGE}<script>var kept = null, other = null;\n{}\
             document.addEventListener('click', function () {{ {} }});\
             setTimeout(function () {{ {} }});</script>",
            script(random, 30),
            script(random, 6),
            script(random, 6),
        );
        let url = Url::parse("https://example.com/").unwrap();
        let mut page = Page::from_html(url, &source);
        page.run_scripts(&mut |_| Err("no network".to_owned()));
        use_page(random, &mut page);
        // A panic inside the interpreter is caught and reported as a note.
        assert!(
            !page.notes.iter().any(|n| n.contains("broke down")),
            "{:?}\n{source}",
            page.notes
        );
    });
}
