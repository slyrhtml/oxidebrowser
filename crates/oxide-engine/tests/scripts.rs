//! What a page's scripts can do to it.

use std::{thread, time::Duration};

use oxide_engine::{Effect, Key, NodeId, Page, Target, Url};

fn run(source: &str) -> Page {
    let url = Url::parse("https://example.com/dir/page?q=1#top").unwrap();
    let mut page = Page::from_html(url, source);
    page.run_scripts(&mut |url| Err(format!("{url} is not here")));
    page
}

fn element(page: &Page, id: &str) -> NodeId {
    page.document().element_by_id(id).expect("no such element")
}

fn text(page: &Page, id: &str) -> String {
    page.document().text_content(element(page, id))
}

fn attribute(page: &Page, id: &str, name: &str) -> Option<String> {
    let document = page.document();
    let element = document.element(element(page, id)).unwrap();
    element.attr(name).map(str::to_owned)
}

/// The text of `#out` after a page runs `script`.
fn out(script: &str) -> String {
    let page = run(&format!(
        "<body><div id=box class=\"a b\"><p id=one>1</p><p class=x>2</p></div>\
         <pre id=out></pre><script>\
         var out = document.getElementById('out');\
         function say(v) {{ out.textContent += String(v) + ';'; }}\
         {script}</script>"
    ));
    assert_eq!(page.notes, Vec::<String>::new());
    text(&page, "out")
}

#[test]
fn scripts_read_and_change_the_document() {
    assert_eq!(
        out("say(document.getElementById('one').textContent);
             say(document.querySelectorAll('#box p').length);
             say(document.querySelector('.x').previousElementSibling.id);
             say(document.getElementsByTagName('P').length);
             say(document.body.tagName);
             say(document.getElementById('nothing'));"),
        "1;2;one;2;BODY;null;"
    );
    assert_eq!(
        out("var box = document.getElementById('box');
             var made = document.createElement('span');
             made.id = 'new'; made.className = 'y'; made.textContent = '<3';
             box.insertBefore(made, box.firstChild);
             say(box.children.length); say(made.outerHTML);
             made.remove(); say(box.children.length);
             box.innerHTML = '<b>bold</b> &amp; plain';
             say(box.firstElementChild.tagName); say(box.textContent);
             say(box.innerHTML); say(box.childNodes.length);
             say(box.firstChild === box.firstElementChild);"),
        "3;<span id=\"new\" class=\"y\">&lt;3</span>;2;B;bold & plain;<b>bold</b> &amp; plain;2;true;"
    );
    assert_eq!(
        out("var box = document.getElementById('box');
             box.append('t', document.createElement('i'));
             box.prepend('s');
             var copy = box.cloneNode(true);
             say(copy.childNodes.length); say(copy.isConnected); say(box.isConnected);
             say(box.contains(box.firstChild)); say(box.contains(copy));
             say(box.matches('div.a')); say(box.firstElementChild.closest('.a').id);"),
        "5;false;true;true;false;true;box;"
    );
}

#[test]
fn classes_styles_and_attributes() {
    let page = run("<div id=d class=' one  two ' data-the-name=v></div><script>
           var d = document.getElementById('d');
           d.classList.add('three', 'one');
           d.classList.remove('two');
           d.classList.toggle('four');
           d.style.backgroundColor = 'red';
           d.style.setProperty('--gap', '2px');
           d.style.width = '10px';
           d.style.width = '';
           d.setAttribute('title', d.dataset.theName + d.classList.length);
           d.hidden = false;
         </script>");
    assert_eq!(attribute(&page, "d", "class").unwrap(), "one three four");
    assert_eq!(
        attribute(&page, "d", "style").unwrap(),
        "background-color: red; --gap: 2px;"
    );
    assert_eq!(attribute(&page, "d", "title").unwrap(), "v3");
    assert_eq!(attribute(&page, "d", "hidden"), None);
}

#[test]
fn what_a_page_says_about_itself() {
    assert_eq!(
        out(
            "say(location.href); say(location.pathname); say(location.search);
             say(location.hash); say(location.origin);
             say(window === globalThis); say(window.document === document);
             say(innerWidth > 0); say(navigator.userAgent);
             localStorage.setItem('k', 5); say(localStorage.getItem('k'));
             say(document.readyState);"
        ),
        "https://example.com/dir/page?q=1#top;/dir/page;?q=1;#top;https://example.com;\
         true;true;true;Oxide;5;loading;"
    );
    let page = run("<title>Before</title><script>document.title = 'After'</script>");
    assert_eq!(page.title.as_deref(), Some("After"));
}

#[test]
fn loading_events_and_their_order() {
    let page = run("<p id=out></p><script>
           function say(v) { document.getElementById('out').textContent += v; }
           window.onload = function () { say('load,'); };
           addEventListener('load', function () { say('added,'); });
           document.addEventListener('DOMContentLoaded', () => say('ready,'));
         </script><script defer>say('not-deferred-when-inline,')</script>");
    assert_eq!(
        text(&page, "out"),
        "not-deferred-when-inline,ready,added,load,"
    );
}

#[test]
fn clicks_reach_handlers() {
    let mut page = run("<p id=out></p>
         <div id=outer><button id=b onclick=\"say('attribute:' + event.type + ',')\">Go</button></div>
         <a id=link href=/next>link</a><a id=other href=/other onclick='return false'>other</a>
         <script>
           function say(v) { document.getElementById('out').textContent += v; }
           var outer = document.getElementById('outer');
           outer.addEventListener('click', function (e) { say('bubble:' + e.target.id + ','); });
           outer.addEventListener('click', () => say('capture,'), true);
           document.getElementById('link').addEventListener('click', e => e.preventDefault());
         </script>");
    let button = element(&page, "b");
    assert!(page.document().hears_clicks(button));
    assert!(page.dispatch(Some(button), "click", None));
    assert_eq!(text(&page, "out"), "capture,attribute:click,bubble:b,");
    assert!(page.take_changes());
    assert!(!page.take_changes());

    let link = element(&page, "link");
    let other = element(&page, "other");
    assert!(!page.dispatch(Some(link), "click", None));
    assert!(!page.dispatch(Some(other), "click", None));
}

#[test]
fn listeners_can_stop_and_leave() {
    let mut page = run("<div id=a><p id=b></p></div><p id=out></p><script>
           function say(v) { document.getElementById('out').textContent += v; }
           var a = document.getElementById('a'), b = document.getElementById('b');
           a.addEventListener('click', () => say('not heard'));
           b.addEventListener('click', e => { say('b,'); e.stopPropagation(); });
           b.addEventListener('click', () => say('once,'), { once: true });
           function gone() { say('gone'); }
           b.addEventListener('click', gone);
           b.removeEventListener('click', gone);
           b.addEventListener('keydown', e => say(e.key + ','));
         </script>");
    let b = element(&page, "b");
    page.dispatch(Some(b), "click", None);
    page.dispatch(Some(b), "click", None);
    page.dispatch(Some(b), "keydown", Some("Enter"));
    assert_eq!(text(&page, "out"), "b,once,b,Enter,");
}

#[test]
fn timers_run_when_due() {
    let mut page = run("<p id=out></p><script>
           function say(v) { document.getElementById('out').textContent += v; }
           setTimeout(say, 20, 'b,');
           setTimeout(() => say('a,'), 0);
           var never = setTimeout(say, 0, 'never');
           clearTimeout(never);
           var times = 0;
           var every = setInterval(function () {
             say('tick,');
             if (++times === 2) clearInterval(every);
           }, 30);
         </script>");
    let mut rounds = 0;
    while let Some(wait) = page.next_timer() {
        thread::sleep(wait + Duration::from_millis(1));
        page.run_timers();
        rounds += 1;
        assert!(rounds < 50, "timers never finished");
    }
    assert_eq!(text(&page, "out"), "a,b,tick,tick,");
}

#[test]
fn styles_added_by_a_script_are_used() {
    let page = run("<p id=p>x</p><script>
           var style = document.createElement('style');
           style.textContent = 'p { display: none }';
           document.head.appendChild(style);
         </script>");
    let p = element(&page, "p");
    let rendered = page.render(
        &oxide_engine::MediaContext {
            width: 800.0,
            height: 600.0,
            ..Default::default()
        },
        &mut Fixed,
    );
    assert!(!rendered.display.hits.iter().any(|h| h.target == Some(p)));
    assert!(!format!("{:?}", rendered.display.items).contains("\"x\""));
}

#[test]
fn a_failing_script_leaves_the_others_and_the_page() {
    let mut page = run("<p id=out>start</p>
         <script>nothing.here()</script>
         <script>this is not a script</script>
         <script>class A {}</script>
         <script src=missing.js></script>
         <script>document.getElementById('out').textContent = 'still here';
           document.addEventListener('click', () => { throw new Error('in a listener'); });
         </script>");
    assert_eq!(text(&page, "out"), "still here");
    assert_eq!(page.notes.len(), 2, "{:?}", page.notes);
    assert!(page.notes[0].contains("nothing"), "{:?}", page.notes);
    assert!(page.notes[1].contains("missing.js"), "{:?}", page.notes);
    let out = element(&page, "out");
    assert!(page.dispatch(Some(out), "click", None));
}

#[test]
fn scripts_that_will_not_end_are_given_up_on() {
    let mut page = run("<p id=out></p><script>
           document.addEventListener('click', () => { while (true) {} });
         </script><script>while (true) {}</script>");
    assert!(page.notes[0].contains("too long"), "{:?}", page.notes);
    let out = element(&page, "out");
    // The load was the first time it was stopped, and the third is the last.
    page.dispatch(Some(out), "click", None);
    assert!(page.is_scripted());
    page.dispatch(Some(out), "click", None);
    assert!(!page.is_scripted());
    assert_eq!(page.next_timer(), None);
}

#[test]
fn what_scripts_cannot_do_to_the_tree() {
    assert_eq!(
        out("var box = document.getElementById('box');
             function fails(f) { try { f(); return 'no'; } catch (e) { return 'yes'; } }
             say(fails(() => box.appendChild(document.body)));
             say(fails(() => box.appendChild(box)));
             say(fails(() => box.appendChild({})));
             say(fails(() => document.createElement('a b')));
             say(fails(() => box.querySelector('[[')));
             say(fails(() => box.setAttribute('\"', '')));
             var deep = box;
             say(fails(() => { for (var i = 0; i < 100000; i++) deep = deep.appendChild(document.createElement('div')); }));
             say(fails(() => { box.innerHTML = '<div>'.repeat(5000); }));"),
        "yes;yes;yes;yes;yes;yes;yes;no;"
    );
}

#[test]
fn only_scripts_are_run() {
    let page = run("<p id=out>0</p>
         <script type='application/ld+json'>{\"a\": 1}</script>
         <script type='text/template'><p></p></script>
         <template><script>document.getElementById('out').textContent = 'template'</script></template>
         <script nomodule>document.getElementById('out').textContent += 'old'</script>
         <script type='text/JavaScript'>document.getElementById('out').textContent += '1'</script>");
    assert_eq!(text(&page, "out"), "01");
    assert_eq!(page.notes, Vec::<String>::new());
}

#[test]
fn scripts_are_not_run_unasked() {
    let url = Url::parse("https://example.com/").unwrap();
    let mut page = Page::from_html(url, "<p id=p>0</p><script>x</script>");
    assert!(page.notes[0].contains("turned off"));
    assert!(!page.is_scripted());
    let p = element(&page, "p");
    assert!(page.dispatch(Some(p), "click", None));
}

#[test]
fn alerts_are_handed_over() {
    let mut page = run("<script>alert('one'); alert(2)</script>");
    assert_eq!(page.take_alerts(), ["one", "2"]);
    assert!(page.take_alerts().is_empty());
}

/// Text that is as wide as it is long.
struct Fixed;

impl oxide_engine::TextMeasurer for Fixed {
    fn width(&mut self, text: &str, font: oxide_engine::Font) -> f32 {
        text.chars().count() as f32 * font.size
    }
}

/// A page with a field, boxes and a form, and a log of what happened to them.
const FORM: &str = "<form id=f action=/sent>
       <input id=text name=q>
       <input id=box type=checkbox name=c>
       <label id=tick for=box>tick</label>
       <input id=one type=radio name=r checked><input id=two type=radio name=r>
       <select id=pick name=s><option>a</option><option>b</option></select>
       <button id=go>Go</button>
     </form>
     <p id=out></p>
     <script>
       function say(v) { document.getElementById('out').textContent += v + ','; }
       var refuse = false;
       document.getElementById('out').addEventListener('empty', function () {
         this.textContent = '';
       });
       ['text', 'box', 'two', 'pick'].forEach(function (id) {
         var control = document.getElementById(id);
         ['click', 'input', 'change'].forEach(function (type) {
           control.addEventListener(type, function (e) {
             say(id + ':' + type + ':' + (control.type === 'checkbox' ? control.checked : control.value));
             if (refuse && type === 'click') e.preventDefault();
           });
         });
       });
       document.getElementById('tick').onclick = () => say('label');
       document.getElementById('text').onkeydown = e => e.key !== 'Backspace';
       document.getElementById('f').onsubmit = function () {
         say('submit');
         return !refuse;
       };
     </script>";

fn log(page: &mut Page) -> String {
    let out = element(page, "out");
    let said = page.document().text_content(out);
    page.dispatch(Some(out), "empty", None);
    said
}

#[test]
fn form_input_is_heard_of() {
    let mut page = run(FORM);
    let (text_field, check, label) = (
        element(&page, "text"),
        element(&page, "box"),
        element(&page, "tick"),
    );

    page.click(text_field);
    page.type_text("hi");
    page.key(Key::Backspace);
    assert_eq!(page.value(text_field), "hi", "the key was refused");
    page.click(label);
    assert_eq!(
        log(&mut page),
        "text:click:,text:input:hi,text:change:hi,label,box:click:true,box:input:true,box:change:true,"
    );
    assert!(page.checked(check));
}

#[test]
fn boxes_and_lists_tell_of_changes_and_can_be_refused() {
    let mut page = run(FORM);
    let (two, one) = (element(&page, "two"), element(&page, "one"));
    page.click(two);
    assert!(page.checked(two) && !page.checked(one));
    assert_eq!(log(&mut page), "two:click:on,two:input:on,two:change:on,");
    // Picking it again changes nothing, so only the click is heard.
    page.click(two);
    assert_eq!(log(&mut page), "two:click:on,");
}

#[test]
fn a_refused_click_leaves_boxes_as_they_were() {
    let mut page = run(&format!("{FORM}<script>refuse = true</script>"));
    let (two, one, check) = (
        element(&page, "two"),
        element(&page, "one"),
        element(&page, "box"),
    );
    page.click(two);
    page.click(check);
    assert!(page.checked(one) && !page.checked(two) && !page.checked(check));

    let go = element(&page, "go");
    assert_eq!(page.click(go), Effect::Redraw);
    assert!(log(&mut page).ends_with("submit,"));
}

#[test]
fn a_form_is_sent_unless_a_script_takes_it_over() {
    let mut page = run(FORM);
    let (text_field, go, pick) = (
        element(&page, "text"),
        element(&page, "go"),
        element(&page, "pick"),
    );
    let second = page
        .document()
        .descendants(pick)
        .filter(|&n| page.document().tag(n) == Some("option"))
        .nth(1)
        .unwrap();
    page.choose(pick, second);
    assert_eq!(log(&mut page), "pick:input:b,pick:change:b,");

    page.click(text_field);
    page.type_text("x");
    let Effect::Submit(sent) = page.key(Key::Enter) else {
        panic!("not sent");
    };
    assert_eq!(sent.url.as_str(), "https://example.com/sent?q=x&r=on&s=b");
    assert!(log(&mut page).ends_with("text:change:x,submit,"));
    assert!(matches!(page.click(go), Effect::Submit(_)));
}

#[test]
fn a_link_inside_what_a_script_listens_to_is_still_a_link() {
    let page = run(
        "<div id=list style='width: 200px'><a href=/next><b>next</b></a>
           <p id=row style='height: 40px'>row</p></div>
         <script>document.getElementById('list').onclick = () => {}</script>",
    );
    let media = oxide_engine::MediaContext {
        width: 800.0,
        height: 600.0,
        ..Default::default()
    };
    let rendered = page.render(&media, &mut Fixed);
    let (rect, url) = rendered.links().next().expect("the link");
    assert_eq!(url.as_str(), "https://example.com/next");
    let offsets = Default::default();
    let at = |point| {
        (
            rendered.target_at(point, [0.0, 0.0], [800.0, 600.0], &offsets),
            rendered.node_at(point, [0.0, 0.0], [800.0, 600.0], &offsets),
        )
    };
    let (target, node) = at([rect.x + 1.0, rect.y + 1.0]);
    assert!(matches!(target, Some(Target::Link(_))), "{target:?}");
    assert_eq!(page.document().tag(node.unwrap()), Some("b"));

    let row = element(&page, "row");
    let (target, node) = at([150.0, rect.y + 45.0]);
    assert_eq!(target, None);
    assert_eq!(node, Some(row));
}

#[test]
fn a_listener_added_later_makes_the_page_need_laying_out() {
    let mut page = run("<p id=a></p><p id=b></p><script>
           document.getElementById('a').onclick = () => {
             document.getElementById('b').addEventListener('click', () => {});
           };
         </script>");
    let (a, b) = (element(&page, "a"), element(&page, "b"));
    assert!(!page.document().hears_clicks(b));
    page.take_changes();
    page.click_event(Some(a));
    assert!(page.document().hears_clicks(b));
    assert!(page.take_changes());
}

#[test]
fn a_page_can_be_built_from_classes_and_json() {
    let mut page = run(r#"<ul id=list></ul><script type="application/json" id=data>
             [{"name": "a", "count": 1}, {"name": "b", "count": 2}]
         </script><script>
           class Row {
             static tag = 'li';
             constructor({ name, count = 0 }) { Object.assign(this, { name, count }); }
             render(into) {
               const item = into.appendChild(document.createElement(Row.tag));
               item.textContent = `${this.name}=${this.count};`;
               item.addEventListener('click', () => { item.textContent = JSON.stringify(this); });
               return item;
             }
           }
           const list = document.getElementById('list');
           const data = JSON.parse(document.getElementById('data').textContent);
           const [first] = data.map(entry => new Row(entry).render(list));
           first.id = 'first';
         </script>"#);
    assert_eq!(page.notes, Vec::<String>::new());
    assert_eq!(text(&page, "list"), "a=1;b=2;");
    let first = element(&page, "first");
    page.click_event(Some(first));
    assert_eq!(text(&page, "first"), r#"{"name":"a","count":1}"#);
}

#[test]
fn a_page_can_wait_for_promises() {
    let mut page = run("<p id=out></p><button id=b>go</button><script>
           const out = document.getElementById('out');
           const say = word => out.textContent += word + ' ';
           const pause = ms => new Promise(done => setTimeout(done, ms));
           (async () => {
             say('start');
             await null;
             say('next');
             await pause(30);
             say('later');
           })();
           document.getElementById('b').addEventListener('click', async () => {
             say('clicked');
             await Promise.resolve();
             say('after');
           });
           say('end');
         </script>");
    // What only waited for a job is done by the time the script is.
    assert_eq!(text(&page, "out"), "start end next ");
    let button = element(&page, "b");
    page.click_event(Some(button));
    assert_eq!(text(&page, "out"), "start end next clicked after ");
    thread::sleep(Duration::from_millis(40));
    page.run_timers();
    assert_eq!(text(&page, "out"), "start end next clicked after later ");
    assert_eq!(page.notes, Vec::<String>::new());
}

/// Loads a page whose other files are those given, noting what is fetched.
fn run_with(files: &[(&str, &str)], source: &str) -> (Page, Vec<String>) {
    let url = Url::parse("https://example.com/dir/page").unwrap();
    let mut page = Page::from_html(url, source);
    let mut fetched = Vec::new();
    page.run_scripts(&mut |url| {
        fetched.push(url.to_string());
        let path = url.as_str().strip_prefix("https://example.com/");
        let found = files.iter().find(|(name, _)| Some(*name) == path);
        match found {
            Some((_, source)) => Ok((url.clone(), (*source).to_owned())),
            None => Err("not here".to_owned()),
        }
    });
    (page, fetched)
}

const SAY: &str =
    "export function say(word) { document.getElementById('out').textContent += word + ' ' }";

#[test]
fn a_page_can_be_made_of_modules() {
    let (page, fetched) = run_with(
        &[
            ("dir/say.js", SAY),
            (
                "dir/main.js",
                "import { say } from './say.js'; import { name } from '/lib/name.js';
                 say(name); say(import.meta.url.split('/').pop()); say(this);",
            ),
            ("lib/name.js", "export const name = 'named'"),
        ],
        "<p id=out></p>
         <script type=module src=main.js></script>
         <script type=module>
           import { say } from './say.js';
           say('inline');
           var kept = 1; say(typeof window.kept);
           const more = await_nothing => import('./say.js');
           more().then(m => m.say('imported'));
         </script>
         <script type=module src=main.js></script>
         <script nomodule>document.getElementById('out').textContent += 'old '</script>
         <script>document.getElementById('out').textContent += 'classic '</script>",
    );
    assert_eq!(page.notes, Vec::<String>::new());
    // Modules wait for the other scripts, and each runs once.
    assert_eq!(
        text(&page, "out"),
        "classic named main.js undefined inline undefined imported "
    );
    assert_eq!(
        fetched,
        [
            "https://example.com/dir/main.js",
            "https://example.com/dir/say.js",
            "https://example.com/lib/name.js",
        ]
    );
}

#[test]
fn import_fetches_only_while_the_page_loads() {
    let (mut page, fetched) = run_with(
        &[("dir/say.js", SAY), ("dir/late.js", "export default 1")],
        "<p id=out></p><button id=b>go</button><script>
           const out = document.getElementById('out');
           import('./say.js').then(m => m.say('early'));
           addEventListener('load', () => import('./say.js').then(m => m.say('loaded')));
           document.getElementById('b').onclick = () => {
             import('./say.js').then(m => m.say('again'));
             import('./late.js').catch(error => out.textContent += error.message);
           };
         </script>",
    );
    assert_eq!(text(&page, "out"), "early loaded ");
    let button = element(&page, "b");
    page.click_event(Some(button));
    assert_eq!(
        text(&page, "out"),
        "early loaded again https://example.com/dir/late.js: \
         modules are only fetched while the page loads"
    );
    assert_eq!(fetched, ["https://example.com/dir/say.js"]);
}

#[test]
fn a_module_that_cannot_be_had_is_noted() {
    let (page, _) = run_with(
        &[("dir/a.js", "import 'bare'")],
        "<p id=out>0</p><script type=module src=a.js></script>
         <script type=module src=gone.js></script>
         <script>document.getElementById('out').textContent = 'ran'</script>",
    );
    assert_eq!(text(&page, "out"), "ran");
    assert!(
        page.notes[0].contains("bare module name"),
        "{:?}",
        page.notes
    );
}
