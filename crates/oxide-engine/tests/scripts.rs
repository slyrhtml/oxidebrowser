//! What a page's scripts can do to it.

use std::{thread, time::Duration};

use oxide_engine::{NodeId, Page, Url};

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
fn only_classic_scripts_run() {
    let page = run("<p id=out>0</p>
         <script type=module>document.getElementById('out').textContent = 'module'</script>
         <script type='application/ld+json'>{\"a\": 1}</script>
         <script type='text/template'><p></p></script>
         <script nomodule type='text/JavaScript'>document.getElementById('out').textContent += '1'</script>");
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
