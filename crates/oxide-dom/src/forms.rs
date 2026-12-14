//! Form controls: what kind each element is, what the user has changed, and
//! what a form would submit.
//!
//! The document keeps the markup's defaults. What the user types or ticks lives
//! in [`FormState`], so that resetting a form is a matter of forgetting it.

use std::collections::HashMap;

use crate::{Document, Element, NodeId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlKind {
    /// A single line of text, including `email`, `search`, `url` and the like.
    Text,
    Password,
    TextArea,
    Checkbox,
    Radio,
    Submit,
    Reset,
    /// A button that does nothing without a script.
    Button,
    Select,
    Hidden,
    /// An `<input>` Oxide cannot operate, such as a file or color picker.
    Unsupported,
    /// The `<summary>` that opens and closes its `<details>`.
    Disclosure,
}

impl ControlKind {
    /// Whether the user types into it.
    pub fn is_text(self) -> bool {
        matches!(self, Self::Text | Self::Password | Self::TextArea)
    }
}

/// The `<summary>` that opens and closes a `<details>`: the first one in it.
pub fn summary_of(doc: &Document, details: NodeId) -> Option<NodeId> {
    if doc.tag(details) != Some("details") {
        return None;
    }
    let mut children = doc.children(details).iter().copied();
    children.find(|&n| doc.tag(n) == Some("summary"))
}

/// For a closed `<details>`, the only child of it that is shown, if it has a
/// summary at all. `None` for anything else, which shows all its children.
pub fn folded(doc: &Document, node: NodeId) -> Option<Option<NodeId>> {
    let element = doc.element(node)?;
    let closed = element.name == "details" && element.attr("open").is_none();
    closed.then(|| summary_of(doc, node))
}

/// The kind of control an element is, if it is one.
pub fn control_kind(doc: &Document, node: NodeId) -> Option<ControlKind> {
    let element = doc.element(node)?;
    let kind = element.attr("type").unwrap_or("").to_ascii_lowercase();
    Some(match element.name.as_str() {
        "summary" if doc.parent(node).and_then(|p| summary_of(doc, p)) == Some(node) => {
            ControlKind::Disclosure
        }
        "textarea" => ControlKind::TextArea,
        "select" => ControlKind::Select,
        "button" => match kind.as_str() {
            "reset" => ControlKind::Reset,
            "button" => ControlKind::Button,
            _ => ControlKind::Submit,
        },
        "input" => match kind.as_str() {
            "password" => ControlKind::Password,
            "checkbox" => ControlKind::Checkbox,
            "radio" => ControlKind::Radio,
            "submit" | "image" => ControlKind::Submit,
            "reset" => ControlKind::Reset,
            "button" => ControlKind::Button,
            "hidden" => ControlKind::Hidden,
            "file" | "color" | "range" => ControlKind::Unsupported,
            // Unknown types are text fields.
            _ => ControlKind::Text,
        },
        _ => return None,
    })
}

/// Whether the control, or a fieldset around it, is disabled.
pub fn disabled(doc: &Document, node: NodeId) -> bool {
    let off = |n: NodeId| doc.element(n).is_some_and(|e| e.attr("disabled").is_some());
    off(node)
        || doc
            .ancestors(node)
            .any(|a| doc.tag(a) == Some("fieldset") && off(a))
}

/// The control a `<label>` stands for.
pub fn labelled_control(doc: &Document, label: NodeId) -> Option<NodeId> {
    let element = doc.element(label).filter(|e| e.name == "label")?;
    let found = match element.attr("for") {
        Some(id) => doc.element_by_id(id),
        None => doc
            .descendants(label)
            .find(|&n| control_kind(doc, n).is_some()),
    };
    found.filter(|&n| control_kind(doc, n).is_some_and(|k| k != ControlKind::Hidden))
}

/// The form a control belongs to.
pub fn form_of(doc: &Document, node: NodeId) -> Option<NodeId> {
    let is_form = |n: &NodeId| doc.tag(*n) == Some("form");
    match doc.element(node)?.attr("form") {
        Some(id) => doc.element_by_id(id).filter(is_form),
        None => doc.ancestors(node).find(is_form),
    }
}

/// Every control of a form, in document order.
pub fn controls(doc: &Document, form: Option<NodeId>) -> impl Iterator<Item = NodeId> + '_ {
    doc.descendants(doc.root())
        .filter(move |&n| control_kind(doc, n).is_some() && form_of(doc, n) == form)
}

/// The options of a select, in order.
pub fn options(doc: &Document, select: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    doc.descendants(select)
        .filter(|&n| doc.tag(n) == Some("option"))
}

/// An option's visible text.
pub fn option_label(doc: &Document, option: NodeId) -> String {
    let text = doc
        .element(option)
        .and_then(|e| e.attr("label"))
        .map_or_else(|| doc.text_content(option), str::to_owned);
    collapse(&text)
}

/// What an option submits.
pub fn option_value(doc: &Document, option: NodeId) -> String {
    doc.element(option)
        .and_then(|e| e.attr("value"))
        .map_or_else(|| collapse(&doc.text_content(option)), str::to_owned)
}

fn collapse(text: &str) -> String {
    text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

/// A movement of the text caret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caret {
    Left,
    Right,
    Start,
    End,
}

/// What the user has done to the forms on a page.
#[derive(Debug, Default, Clone)]
pub struct FormState {
    values: HashMap<NodeId, String>,
    checked: HashMap<NodeId, bool>,
    /// The chosen option of each select.
    selected: HashMap<NodeId, NodeId>,
    focus: Option<NodeId>,
    /// Byte position in the focused text field's value.
    caret: usize,
}

impl FormState {
    pub fn focus(&self) -> Option<NodeId> {
        self.focus
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// Focuses a control, putting the caret at the end of its text.
    pub fn set_focus(&mut self, doc: &Document, node: Option<NodeId>) {
        self.focus = node;
        self.caret = node.map_or(0, |n| self.value(doc, n).len());
    }

    /// The text in a field.
    pub fn value(&self, doc: &Document, node: NodeId) -> String {
        if let Some(value) = self.values.get(&node) {
            return value.clone();
        }
        match control_kind(doc, node) {
            Some(ControlKind::TextArea) => doc.text_content(node),
            Some(kind) => {
                let value = doc.element(node).and_then(|e| e.attr("value"));
                let value = value.unwrap_or("");
                if kind.is_text() {
                    value.replace(['\r', '\n'], "")
                } else {
                    value.to_owned()
                }
            }
            None => String::new(),
        }
    }

    pub fn checked(&self, doc: &Document, node: NodeId) -> bool {
        self.checked.get(&node).copied().unwrap_or_else(|| {
            doc.element(node)
                .is_some_and(|e| e.attr("checked").is_some())
        })
    }

    pub fn selected(&self, doc: &Document, select: NodeId) -> Option<NodeId> {
        self.selected.get(&select).copied().or_else(|| {
            options(doc, select)
                .find(|&o| doc.element(o).is_some_and(|e| e.attr("selected").is_some()))
                .or_else(|| options(doc, select).next())
        })
    }

    pub fn select(&mut self, doc: &Document, select: NodeId, option: NodeId) {
        if options(doc, select).any(|o| o == option) {
            self.selected.insert(select, option);
        }
    }

    /// Replaces the text of a field, as a script does.
    pub fn set_value(&mut self, node: NodeId, value: &str) {
        if self.focus == Some(node) {
            self.caret = value.len();
        }
        self.values.insert(node, value.to_owned());
    }

    /// Ticks or unticks a box, leaving any others alone.
    pub fn set_checked(&mut self, node: NodeId, checked: bool) {
        self.checked.insert(node, checked);
    }

    /// Puts every box back as it was in `before`, when a click is undone.
    pub fn restore_checks(&mut self, before: &FormState) {
        self.checked.clone_from(&before.checked);
    }

    /// Ticks or unticks a checkbox, or picks a radio button.
    pub fn activate_check(&mut self, doc: &Document, node: NodeId) {
        match control_kind(doc, node) {
            Some(ControlKind::Checkbox) => {
                let now = !self.checked(doc, node);
                self.checked.insert(node, now);
            }
            Some(ControlKind::Radio) => {
                // Only one of a named group in the same form is picked.
                let name = |n: NodeId| doc.element(n).and_then(|e| e.attr("name"));
                if let Some(group) = name(node).filter(|g| !g.is_empty()) {
                    let others: Vec<NodeId> = controls(doc, form_of(doc, node))
                        .filter(|&n| {
                            control_kind(doc, n) == Some(ControlKind::Radio)
                                && name(n) == Some(group)
                        })
                        .collect();
                    for other in others {
                        self.checked.insert(other, false);
                    }
                }
                self.checked.insert(node, true);
            }
            _ => {}
        }
    }

    /// Puts a form's controls back to what the markup says.
    pub fn reset(&mut self, doc: &Document, form: NodeId) {
        for node in controls(doc, Some(form)) {
            self.values.remove(&node);
            self.checked.remove(&node);
            self.selected.remove(&node);
        }
        if let Some(focus) = self.focus {
            self.set_focus(doc, Some(focus));
        }
    }

    /// The focused text field, its value and a caret position inside it, if it
    /// can be typed into.
    fn editing(&mut self, doc: &Document) -> Option<(NodeId, ControlKind, String)> {
        let node = self.focus?;
        let kind = control_kind(doc, node).filter(|k| k.is_text())?;
        if disabled(doc, node)
            || doc
                .element(node)
                .is_some_and(|e| e.attr("readonly").is_some())
        {
            return None;
        }
        let value = self.value(doc, node);
        self.caret = self.caret.min(value.len());
        while !value.is_char_boundary(self.caret) {
            self.caret -= 1;
        }
        Some((node, kind, value))
    }

    /// Types `text` at the caret. Returns whether anything changed.
    pub fn insert(&mut self, doc: &Document, text: &str) -> bool {
        let Some((node, kind, mut value)) = self.editing(doc) else {
            return false;
        };
        let mut text: String = if kind == ControlKind::TextArea {
            text.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            text.replace(['\r', '\n'], "")
        };
        text.retain(|c| !c.is_control() || c == '\n' || c == '\t');
        let longest = doc
            .element(node)
            .and_then(|e: &Element| e.attr("maxlength")?.trim().parse::<usize>().ok());
        if let Some(longest) = longest {
            let room = longest.saturating_sub(value.chars().count());
            if let Some((end, _)) = text.char_indices().nth(room) {
                text.truncate(end);
            }
        }
        if text.is_empty() {
            return false;
        }
        value.insert_str(self.caret, &text);
        self.caret += text.len();
        self.values.insert(node, value);
        true
    }

    /// Removes the character before the caret.
    pub fn backspace(&mut self, doc: &Document) -> bool {
        let Some((node, _, mut value)) = self.editing(doc) else {
            return false;
        };
        let Some(previous) = value[..self.caret].chars().next_back() else {
            return false;
        };
        self.caret -= previous.len_utf8();
        value.remove(self.caret);
        self.values.insert(node, value);
        true
    }

    /// Removes the character after the caret.
    pub fn delete(&mut self, doc: &Document) -> bool {
        let Some((node, _, mut value)) = self.editing(doc) else {
            return false;
        };
        if self.caret >= value.len() {
            return false;
        }
        value.remove(self.caret);
        self.values.insert(node, value);
        true
    }

    pub fn move_caret(&mut self, doc: &Document, to: Caret) -> bool {
        let Some((_, _, value)) = self.editing(doc) else {
            return false;
        };
        let before = self.caret;
        self.caret = match to {
            Caret::Left => value[..before]
                .chars()
                .next_back()
                .map_or(0, |c| before - c.len_utf8()),
            Caret::Right => value[before..]
                .chars()
                .next()
                .map_or(before, |c| before + c.len_utf8()),
            // Within the current line of a text area.
            Caret::Start => value[..before].rfind('\n').map_or(0, |i| i + 1),
            Caret::End => value[before..]
                .find('\n')
                .map_or(value.len(), |i| before + i),
        };
        self.caret != before
    }

    /// The names and values `form` would send, given the button pressed.
    pub fn entries(
        &self,
        doc: &Document,
        form: NodeId,
        submitter: Option<NodeId>,
    ) -> Vec<(String, String)> {
        let mut entries = Vec::new();
        for node in controls(doc, Some(form)) {
            let Some(element) = doc.element(node) else {
                continue;
            };
            let Some(name) = element.attr("name").filter(|n| !n.is_empty()) else {
                continue;
            };
            if disabled(doc, node) {
                continue;
            }
            let value = match control_kind(doc, node) {
                Some(ControlKind::Text | ControlKind::Password) => self.value(doc, node),
                // Line breaks are sent as CRLF.
                Some(ControlKind::TextArea) => self.value(doc, node).replace('\n', "\r\n"),
                Some(ControlKind::Hidden) => element.attr("value").unwrap_or("").to_owned(),
                Some(ControlKind::Checkbox | ControlKind::Radio) => {
                    if !self.checked(doc, node) {
                        continue;
                    }
                    element.attr("value").unwrap_or("on").to_owned()
                }
                Some(ControlKind::Submit) if submitter == Some(node) => {
                    element.attr("value").unwrap_or("").to_owned()
                }
                Some(ControlKind::Select) => match self.selected(doc, node) {
                    Some(option) => option_value(doc, option),
                    None => continue,
                },
                _ => continue,
            };
            entries.push((name.to_owned(), value));
        }
        entries
    }
}
