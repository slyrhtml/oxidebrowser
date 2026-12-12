//! Using a page's forms: clicks, typing and submission.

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
        let had = self.forms.focus().is_some();
        self.forms.set_focus(&self.document, None);
        redraw(had)
    }

    /// Moves focus to the next control on screen, or the one before.
    pub fn focus_next(&mut self, rendered: &Rendered, backwards: bool) -> Effect {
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
        let node = labelled_control(&self.document, target).unwrap_or(target);
        let Some(kind) = control_kind(&self.document, node) else {
            return Effect::None;
        };
        if disabled(&self.document, node) {
            return Effect::None;
        }
        match kind {
            ControlKind::Text | ControlKind::Password | ControlKind::TextArea => {
                self.forms.set_focus(&self.document, Some(node));
                Effect::Redraw
            }
            ControlKind::Select => {
                self.forms.set_focus(&self.document, Some(node));
                self.choices(node)
            }
            // A mouse click does not leave a focus ring on these.
            _ => {
                let blurred = self.blur();
                match self.activate(node, kind) {
                    Effect::None => blurred,
                    effect => effect,
                }
            }
        }
    }

    /// Presses a button or ticks a box.
    fn activate(&mut self, node: NodeId, kind: ControlKind) -> Effect {
        match kind {
            ControlKind::Checkbox | ControlKind::Radio => {
                self.forms.activate_check(&self.document, node);
                Effect::Redraw
            }
            ControlKind::Submit => form_of(&self.document, node)
                .map_or(Effect::Refused(NEEDS_SCRIPT), |form| {
                    self.submit(form, Some(node))
                }),
            ControlKind::Reset => match form_of(&self.document, node) {
                Some(form) => {
                    self.forms.reset(&self.document, form);
                    Effect::Redraw
                }
                None => Effect::None,
            },
            ControlKind::Button => Effect::Refused(NEEDS_SCRIPT),
            ControlKind::Unsupported => Effect::Refused("Oxide cannot use this control yet"),
            _ => Effect::None,
        }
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
        self.forms.select(&self.document, select, option);
        Effect::Redraw
    }

    /// Text typed or pasted while a control has focus.
    pub fn type_text(&mut self, text: &str) -> Effect {
        redraw(self.forms.insert(&self.document, text))
    }

    pub fn key(&mut self, key: Key) -> Effect {
        let Some((node, kind)) = self.focused() else {
            return Effect::None;
        };
        let doc = &self.document;
        match key {
            Key::Backspace => redraw(self.forms.backspace(doc)),
            Key::Delete => redraw(self.forms.delete(doc)),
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
                ControlKind::TextArea => redraw(self.forms.insert(doc, "\n")),
                ControlKind::Select => self.choices(node),
                ControlKind::Submit | ControlKind::Reset | ControlKind::Button => {
                    self.activate(node, kind)
                }
                _ => self.submit_implicitly(node),
            },
            // In a text field a space arrives as text.
            Key::Space => match kind {
                _ if kind.is_text() => Effect::None,
                ControlKind::Select => self.choices(node),
                _ => self.activate(node, kind),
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
            Some(button) => self.submit(form, Some(button)),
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
                    self.submit(form, None)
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
