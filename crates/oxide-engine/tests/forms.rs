//! Typing into, ticking and sending forms.

use oxide_engine::{Effect, Key, NodeId, Page, Submission, Url};

fn page(body: &str) -> Page {
    let url = Url::parse("https://example.com/dir/page?old=1").unwrap();
    Page::from_html(url, &format!("<!DOCTYPE html>{body}"))
}

fn id(page: &Page, id: &str) -> NodeId {
    page.document().element_by_id(id).expect("the element")
}

fn click(page: &mut Page, target: &str) -> Effect {
    let node = id(page, target);
    page.click(node)
}

fn sent(effect: Effect) -> Submission {
    match effect {
        Effect::Submit(submission) => submission,
        other => panic!("not sent: {other:?}"),
    }
}

#[test]
fn a_get_form_puts_what_was_typed_and_ticked_in_the_address() {
    let mut page = page(
        "<form action=find>
           <input id=q name=q value=ab>
           <input type=hidden name=h value='x y'>
           <input type=checkbox name=c id=c>
           <input type=checkbox name=unticked>
           <input name=skipped disabled value=no>
           <input value=unnamed>
           <textarea name=t>one\ntwo</textarea>
           <select name=s><option>First<option value=2 selected>Second</select>
           <input type=submit name=go value=Go id=go>
         </form>",
    );
    click(&mut page, "q");
    assert_eq!(page.type_text("c&d"), Effect::Redraw);
    click(&mut page, "c");
    let submission = sent(click(&mut page, "go"));
    assert_eq!(submission.body, None);
    assert_eq!(
        submission.url.as_str(),
        "https://example.com/dir/find?q=abc%26d&h=x+y&c=on&t=one%0D%0Atwo&s=2&go=Go"
    );
}

#[test]
fn a_post_form_sends_its_values_in_the_body() {
    let mut page = page(
        "<form method=post><input name=user id=u><input type=password name=pass id=p>
         <button id=b>Sign in</button></form>",
    );
    click(&mut page, "u");
    page.type_text("ada");
    click(&mut page, "p");
    page.type_text("secret");
    let submission = sent(page.key(Key::Enter));
    // With no action the form goes back to the page it is on.
    assert_eq!(
        submission.url.as_str(),
        "https://example.com/dir/page?old=1"
    );
    assert_eq!(
        submission.body.as_deref(),
        Some(&b"user=ada&pass=secret"[..])
    );
}

#[test]
fn editing_happens_at_the_caret_and_respects_limits() {
    let mut page = page(
        "<input id=a maxlength=4><input id=r value=fixed readonly>
         <textarea id=t></textarea>",
    );
    let a = id(&page, "a");
    page.click(a);
    page.type_text("héllo\n");
    assert_eq!(page.value(a), "héll");
    page.key(Key::Left);
    page.key(Key::Left);
    page.key(Key::Backspace);
    assert_eq!(page.value(a), "hll");
    page.key(Key::Home);
    page.key(Key::Delete);
    page.type_text("a");
    assert_eq!(page.value(a), "all");

    let r = id(&page, "r");
    page.click(r);
    assert_eq!(page.type_text("x"), Effect::None);
    assert_eq!(page.value(r), "fixed");

    let t = id(&page, "t");
    page.click(t);
    page.type_text("one");
    page.key(Key::Enter);
    page.type_text("two");
    assert_eq!(page.value(t), "one\ntwo");
    page.key(Key::Home);
    page.type_text(">");
    assert_eq!(page.value(t), "one\n>two");
}

#[test]
fn radios_are_exclusive_labels_work_and_reset_restores() {
    let mut page = page(
        "<form>
           <input type=radio name=n id=one checked>
           <label id=label><input type=radio name=n id=two> Two</label>
           <label for=box id=for>Box</label><input type=checkbox id=box>
           <fieldset disabled><input type=checkbox id=off></fieldset>
           <input type=reset id=reset>
         </form>",
    );
    let (one, two, boxed, off) = (
        id(&page, "one"),
        id(&page, "two"),
        id(&page, "box"),
        id(&page, "off"),
    );
    click(&mut page, "label");
    assert!(page.checked(two) && !page.checked(one));
    click(&mut page, "for");
    assert!(page.checked(boxed));
    assert_eq!(page.click(off), Effect::None);
    assert!(!page.checked(off));
    click(&mut page, "reset");
    assert!(page.checked(one) && !page.checked(two) && !page.checked(boxed));
}

#[test]
fn enter_without_a_button_only_sends_a_single_field() {
    let mut one = page("<form><input name=q id=q></form>");
    click(&mut one, "q");
    assert!(matches!(one.key(Key::Enter), Effect::Submit(_)));

    let mut two = page("<form><input name=a id=q><input name=b></form>");
    click(&mut two, "q");
    assert_eq!(two.key(Key::Enter), Effect::None);
}

#[test]
fn what_cannot_be_done_is_said() {
    let mut page = page(
        "<button type=button id=script>Go</button>
         <form method=post enctype=multipart/form-data><button id=upload>Send</button></form>
         <form action='javascript:run()'><button id=run>Run</button></form>",
    );
    for target in ["script", "upload", "run"] {
        assert!(
            matches!(click(&mut page, target), Effect::Refused(_)),
            "{target}"
        );
    }
}
