//! Using a page's forms: clicks, typing and submission.

use std::sync::Arc;

use oxide_dom::{
    NodeId,
    forms::{
        Caret, ControlKind, control_kind, controls, disabled, form_of, labelled_control,
        option_label, options,
    },
};
use oxide_network::Url;

use crate::{Page, Rendered};

/// A form on its way to a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submission {
    pub url: Url,
    /// The `application/x-www-form-urlencoded` body of a POST, or `None` when
    /// the values are already in the address.
    pub body: Option<Vec<u8>>,
    pub new_tab: bool,
}

/// What the browser has to do after input reaches a form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Nothing changed.
    None,
    /// The page looks different.
    Redraw,
    Submit(Submission),
    /// Ask the user to pick an option of a select.
    Choose {
        select: NodeId,
        options: Vec<(NodeId, String)>,
        selected: Option<NodeId>,
    },
    /// Something was asked for that Oxide cannot do.
    Refused(&'static str),
}

/// A key that means something to a form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Enter,
    Space,
    Escape,
}

impl Key {
    /// What `KeyboardEvent.key` calls it.
    fn name(self) -> &'static str {
        match self {
            Key::Backspace => "Backspace",
            Key::Delete => "Delete",
            Key::Left => "ArrowLeft",
            Key::Right => "ArrowRight",
            Key::Up => "ArrowUp",
            Key::Down => "ArrowDown",
            Key::Home => "Home",
            Key::End => "End",
            Key::Enter => "Enter",
            Key::Space => " ",
            Key::Escape => "Escape",
        }
    }
}

const NEEDS_SCRIPT: &str = "that button needs JavaScript, which Oxide does not run yet";

fn redraw(changed: bool) -> Effect {
    if changed {
        Effect::Redraw
    } else {
        Effect::None
    }
}

impl Page {
    /// The focused control and its kind.
    pub fn focused(&self) -> Option<(NodeId, ControlKind)> {
        let node = self.forms.focus()?;
        Some((node, control_kind(&self.document, node)?))
    }

    /// The kind of control a click on `target` would reach.
    pub fn kind_of(&self, target: NodeId) -> Option<ControlKind> {
        let node = labelled_control(&self.document, target).unwrap_or(target);
        control_kind(&self.document, node)
    }

    /// The text of a field, as it would be sent.
    pub fn value(&self, field: NodeId) -> String {
        self.forms.value(&self.document, field)
    }

    pub fn checked(&self, control: NodeId) -> bool {
        self.forms.checked(&self.document, control)
    }

    /// Takes focus off any control.
    pub fn blur(&mut self) -> Effect {
        self.commit();
        let had = self.forms.focus().is_some();
        self.forms.set_focus(&self.document, None);
        redraw(had)
    }

    /// Moves focus to the next control on screen, or the one before.
    pub fn focus_next(&mut self, rendered: &Rendered, backwards: bool) -> Effect {
        self.commit();
        let order: Vec<NodeId> = self
            .document
            .descendants(self.document.root())
            .filter(|&n| {
                control_kind(&self.document, n)
                    .is_some_and(|k| !matches!(k, ControlKind::Hidden | ControlKind::Unsupported))
                    && !disabled(&self.document, n)
                    && rendered.control_rect(n).is_some()
            })
            .collect();
        let at = self
            .forms
            .focus()
            .and_then(|f| order.iter().position(|&n| n == f));
        let next = match (at, backwards) {
            _ if order.is_empty() => None,
            (None, false) => order.first(),
            (None, true) => order.last(),
            (Some(at), false) => order.get((at + 1) % order.len()),
            (Some(at), true) => order.get((at + order.len() - 1) % order.len()),
        };
        let next = next.copied();
        self.forms.set_focus(&self.document, next);
        redraw(next.is_some())
    }

    /// A click on a control or on its label.
    pub fn click(&mut self, target: NodeId) -> Effect {
        self.click_at(target, target)
    }

    /// A click on `node`, which is in or is the control or label `target`.
    /// Scripts hear of it first, and may stop what it would do.
    pub fn click_at(&mut self, target: NodeId, node: NodeId) -> Effect {
        let control = labelled_control(&self.document, target).unwrap_or(target);
        let Some(kind) = control_kind(&self.document, control) else {
            return Effect::None;
        };
        // Leaving a field comes before the click that leaves it.
        if self.forms.focus() != Some(control) {
            self.commit();
        }
        // A click on a label is one on the label before one on its control.
        let mut node = node;
        if control != target {
            if !self.click_event(Some(node)) {
                return Effect::None;
            }
            node = control;
        }
        if disabled(&self.document, control) {
            return Effect::None;
        }
        match kind {
            ControlKind::Text | ControlKind::Password | ControlKind::TextArea => {
                self.click_event(Some(node));
                self.forms.set_focus(&self.document, Some(control));
                Effect::Redraw
            }
            ControlKind::Select => {
                if !self.click_event(Some(node)) {
                    return Effect::None;
                }
                self.forms.set_focus(&self.document, Some(control));
                self.choices(control)
            }
            // A mouse click does not leave a focus ring on these.
            _ => {
                let blurred = self.blur();
                match self.press(control, kind, node) {
                    Effect::None => blurred,
                    effect => effect,
                }
            }
        }
    }

    /// A click on a button or a box, by mouse or key.
    fn press(&mut self, control: NodeId, kind: ControlKind, node: NodeId) -> Effect {
        match kind {
            // Scripts see a box as the click leaves it, and may put it back.
            ControlKind::Checkbox | ControlKind::Radio if self.is_scripted() => {
                let before = self.forms.clone();
                let was = self.checked(control);
                self.forms.activate_check(&self.document, control);
                if !self.click_event(Some(node)) {
                    self.forms.restore_checks(&before);
                } else if self.checked(control) != was {
                    self.dispatch(Some(control), "input", None);
                    self.dispatch(Some(control), "change", None);
                }
                Effect::Redraw
            }
            _ => {
                if !self.click_event(Some(node)) {
                    return Effect::None;
                }
                self.activate(control, kind)
            }
        }
    }

    /// Does what a button or a box does.
    fn activate(&mut self, node: NodeId, kind: ControlKind) -> Effect {
        match kind {
            ControlKind::Checkbox | ControlKind::Radio => {
                self.forms.activate_check(&self.document, node);
                Effect::Redraw
            }
            ControlKind::Submit => match form_of(&self.document, node) {
                Some(form) => self.send(form, Some(node)),
                None => self.needs_script(),
            },
            ControlKind::Reset => match form_of(&self.document, node) {
                Some(form) => {
                    self.forms.reset(&self.document, form);
                    Effect::Redraw
                }
                None => Effect::None,
            },
            ControlKind::Button => self.needs_script(),
            ControlKind::Disclosure => self.toggle(node),
            ControlKind::Unsupported => Effect::Refused("Oxide cannot use this control yet"),
            _ => Effect::None,
        }
    }

    /// Opens or closes the `<details>` a summary belongs to.
    fn toggle(&mut self, summary: NodeId) -> Effect {
        let Some(details) = self.document.parent(summary) else {
            return Effect::None;
        };
        let document = Arc::make_mut(&mut self.document);
        if !document.remove_attribute(details, "open") {
            document.set_attribute(details, "open", "");
        }
        self.after_change();
        Effect::Redraw
    }

    /// What a button does that only a script could give something to do.
    fn needs_script(&self) -> Effect {
        match self.is_scripted() {
            true => Effect::None,
            false => Effect::Refused(NEEDS_SCRIPT),
        }
    }

    /// Submits a form, unless a script takes it over.
    fn send(&mut self, form: NodeId, button: Option<NodeId>) -> Effect {
        self.commit();
        if !self.dispatch(Some(form), "submit", None) {
            return Effect::Redraw;
        }
        self.submit(form, button)
    }

    fn choices(&self, select: NodeId) -> Effect {
        Effect::Choose {
            select,
            options: options(&self.document, select)
                .map(|o| (o, option_label(&self.document, o)))
                .collect(),
            selected: self.forms.selected(&self.document, select),
        }
    }

    /// Picks an option of a select.
    pub fn choose(&mut self, select: NodeId, option: NodeId) -> Effect {
        let was = self.forms.selected(&self.document, select);
        self.forms.select(&self.document, select, option);
        if self.forms.selected(&self.document, select) != was {
            self.dispatch(Some(select), "input", None);
            self.dispatch(Some(select), "change", None);
        }
        Effect::Redraw
    }

    /// Text typed or pasted while a control has focus.
    pub fn type_text(&mut self, text: &str) -> Effect {
        let changed = self.forms.insert(&self.document, text);
        self.edit(changed)
    }

    /// Passes on a change to the focused field's text.
    fn edit(&mut self, changed: bool) -> Effect {
        if changed && let Some(field) = self.forms.focus() {
            self.typed(field);
        }
        redraw(changed)
    }

    pub fn key(&mut self, key: Key) -> Effect {
        let Some((node, _)) = self.focused() else {
            return Effect::None;
        };
        if !self.dispatch(Some(node), "keydown", Some(key.name())) {
            return Effect::Redraw;
        }
        // A script may have moved focus or changed the control.
        let Some((node, kind)) = self.focused() else {
            return Effect::None;
        };
        let doc = &self.document;
        match key {
            Key::Backspace => {
                let changed = self.forms.backspace(doc);
                self.edit(changed)
            }
            Key::Delete => {
                let changed = self.forms.delete(doc);
                self.edit(changed)
            }
            Key::Left => redraw(self.forms.move_caret(doc, Caret::Left)),
            Key::Right => redraw(self.forms.move_caret(doc, Caret::Right)),
            Key::Home => redraw(self.forms.move_caret(doc, Caret::Start)),
            Key::End => redraw(self.forms.move_caret(doc, Caret::End)),
            Key::Up | Key::Down if kind == ControlKind::Select => {
                let all: Vec<NodeId> = options(doc, node).collect();
                let at = self
                    .forms
                    .selected(doc, node)
                    .and_then(|s| all.iter().position(|&o| o == s))
                    .unwrap_or(0);
                let next = if key == Key::Up {
                    at.saturating_sub(1)
                } else {
                    (at + 1).min(all.len().saturating_sub(1))
                };
                match all.get(next) {
                    Some(&option) => self.choose(node, option),
                    None => Effect::None,
                }
            }
            Key::Up | Key::Down => Effect::None,
            Key::Enter => match kind {
                ControlKind::TextArea => {
                    let changed = self.forms.insert(doc, "\n");
                    self.edit(changed)
                }
                ControlKind::Select => self.choices(node),
                ControlKind::Submit
                | ControlKind::Reset
                | ControlKind::Button
                | ControlKind::Disclosure => self.press(node, kind, node),
                _ => self.submit_implicitly(node),
            },
            // In a text field a space arrives as text.
            Key::Space => match kind {
                _ if kind.is_text() => Effect::None,
                ControlKind::Select => self.choices(node),
                _ => self.press(node, kind, node),
            },
            Key::Escape => self.blur(),
        }
    }

    /// Enter in a field presses the form's first submit button. A form without
    /// one is sent only if it has a single text field.
    fn submit_implicitly(&mut self, field: NodeId) -> Effect {
        let Some(form) = form_of(&self.document, field) else {
            return Effect::None;
        };
        let button = controls(&self.document, Some(form))
            .find(|&n| control_kind(&self.document, n) == Some(ControlKind::Submit));
        match button {
            Some(button) if disabled(&self.document, button) => Effect::None,
            // Enter presses the button, as far as scripts can tell.
            Some(button) => self.press(button, ControlKind::Submit, button),
            None => {
                let fields = controls(&self.document, Some(form))
                    .filter(|&n| {
                        matches!(
                            control_kind(&self.document, n),
                            Some(ControlKind::Text | ControlKind::Password)
                        )
                    })
                    .count();
                if fields == 1 {
                    self.send(form, None)
                } else {
                    Effect::None
                }
            }
        }
    }

    fn submit(&self, form: NodeId, button: Option<NodeId>) -> Effect {
        // A button may override where and how its form is sent.
        let setting = |own: &str, name: &str| {
            button
                .and_then(|b| self.document.element(b)?.attr(own))
                .or_else(|| self.document.element(form)?.attr(name))
                .unwrap_or("")
                .trim()
                .to_owned()
        };
        let action = setting("formaction", "action");
        let target = if action.is_empty() {
            self.url.clone()
        } else {
            match self.base.join(&action) {
                Ok(url) => url,
                Err(_) => return Effect::Refused("this form has an invalid address"),
            }
        };
        if target.scheme() == "javascript" {
            return Effect::Refused(NEEDS_SCRIPT);
        }
        let method = setting("formmethod", "method").to_ascii_lowercase();
        if method == "dialog" {
            return Effect::None;
        }
        let post = method == "post";
        let encoding = setting("formenctype", "enctype").to_ascii_lowercase();
        if post && !encoding.is_empty() && encoding != "application/x-www-form-urlencoded" {
            return Effect::Refused("Oxide cannot send this kind of form yet");
        }
        let values = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(self.forms.entries(&self.document, form, button))
            .finish();
        let new_tab = setting("formtarget", "target").eq_ignore_ascii_case("_blank");
        let mut url = target;
        let body = if post {
            Some(values.into_bytes())
        } else {
            url.set_query(Some(&values));
            None
        };
        Effect::Submit(Submission { url, body, new_tab })
    }
}
