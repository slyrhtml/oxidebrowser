//! What a form control shows, and how big it is when the style does not say.

use std::sync::Arc;

use oxide_dom::{
    Document, NodeId,
    forms::{ControlKind, FormState, disabled, option_label, options},
};
use oxide_style::{Color, ComputedStyle};

use crate::{
    Line, Rect,
    boxes::{InlineItem, Span},
};

/// The content size of a checkbox or radio button.
pub(crate) const CHECK_SIZE: (f32, f32) = (13.0, 13.0);

/// Average character width, as a share of the font size.
const CHARACTER: f32 = 0.6;

const PLACEHOLDER: Color = Color::rgb(117, 117, 117);

/// A form control, as the painter needs to know it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Control {
    pub kind: ControlKind,
    pub checked: bool,
    pub focused: bool,
    pub disabled: bool,
    /// The content size used where the style gives none.
    pub(crate) size: Option<(f32, f32)>,
}

impl Control {
    /// Whether content that does not fit is cut off.
    pub fn clips(&self) -> bool {
        self.kind.is_text() || self.kind == ControlKind::Select
    }
}

pub(crate) fn describe(
    doc: &Document,
    forms: &FormState,
    node: NodeId,
    kind: ControlKind,
    style: &ComputedStyle,
) -> Control {
    let count = |name: &str, default: u16| {
        doc.element(node)
            .and_then(|e| e.attr(name)?.trim().parse::<u16>().ok())
            .filter(|&n| n > 0)
            .unwrap_or(default)
            .min(1000)
    };
    let wide = |characters: u16| f32::from(characters) * CHARACTER * style.font_size;
    let line = style.line_height_px();
    let size = match kind {
        ControlKind::Text | ControlKind::Password => Some((wide(count("size", 20)), line)),
        ControlKind::TextArea => {
            Some((wide(count("cols", 20)), f32::from(count("rows", 2)) * line))
        }
        _ => None,
    };
    Control {
        kind,
        checked: forms.checked(doc, node),
        focused: forms.focus() == Some(node),
        disabled: disabled(doc, node),
        size,
    }
}

/// The inline content of a control other than a `<button>` element.
pub(crate) fn content(
    doc: &Document,
    forms: &FormState,
    node: NodeId,
    kind: ControlKind,
    span: &Span,
) -> Vec<InlineItem> {
    // Text in a control is not part of a link around it.
    let span = Span {
        target: None,
        ..span.clone()
    };
    let attr = |name: &str| doc.element(node).and_then(|e| e.attr(name));
    let text = |text: String| InlineItem::Text(text, span.clone());
    // Something must be on the line to give the control a baseline.
    let or_blank = |label: String| {
        if label.is_empty() {
            text(" ".to_owned())
        } else {
            text(label)
        }
    };
    match kind {
        ControlKind::Text | ControlKind::Password | ControlKind::TextArea => {
            let value = forms.value(doc, node);
            let shown = |part: &str| {
                if kind == ControlKind::Password {
                    "•".repeat(part.chars().count())
                } else {
                    part.to_owned()
                }
            };
            let caret = (forms.focus() == Some(node)).then(|| {
                let mut at = forms.caret().min(value.len());
                while !value.is_char_boundary(at) {
                    at -= 1;
                }
                at
            });
            if value.is_empty() {
                let mut items = Vec::new();
                if caret.is_some() {
                    items.push(InlineItem::Caret);
                }
                items.push(match attr("placeholder").filter(|p| !p.is_empty()) {
                    Some(placeholder) => {
                        let mut style: ComputedStyle = span.style.as_ref().clone();
                        style.color = PLACEHOLDER;
                        InlineItem::Text(
                            placeholder.to_owned(),
                            Span {
                                style: Arc::new(style),
                                ..span.clone()
                            },
                        )
                    }
                    None => text(" ".to_owned()),
                });
                return items;
            }
            match caret {
                Some(at) => vec![
                    text(shown(&value[..at])),
                    InlineItem::Caret,
                    text(shown(&value[at..])),
                ],
                None => vec![text(shown(&value))],
            }
        }
        ControlKind::Submit | ControlKind::Reset | ControlKind::Button => {
            let default = match kind {
                ControlKind::Submit => "Submit",
                ControlKind::Reset => "Reset",
                _ => "",
            };
            vec![or_blank(attr("value").unwrap_or(default).to_owned())]
        }
        ControlKind::Select => {
            let label = forms
                .selected(doc, node)
                .map_or_else(String::new, |o| option_label(doc, o));
            let mut items = vec![or_blank(label)];
            // A drop-down is as wide as its widest choice. Measuring a few of
            // the longest is enough to find it.
            let mut choices: Vec<String> =
                options(doc, node).map(|o| option_label(doc, o)).collect();
            choices.sort_by_key(|c| std::cmp::Reverse(c.chars().count()));
            items.extend(
                choices
                    .into_iter()
                    .take(8)
                    .map(|c| InlineItem::Room(c, span.clone())),
            );
            items
        }
        ControlKind::Unsupported => vec![text("Not supported".to_owned())],
        ControlKind::Checkbox
        | ControlKind::Radio
        | ControlKind::Hidden
        | ControlKind::Disclosure => Vec::new(),
    }
}

/// Moves a control's text to where it shows: centered in a box taller than it,
/// and scrolled so that the caret is inside.
pub(crate) fn place(lines: &mut [Line], control: Control, area: Rect, text_height: f32) {
    let tall = control.kind == ControlKind::TextArea;
    let caret = lines.iter().find(|line| line.caret.is_some());
    let across = caret
        .and_then(|line| line.caret)
        .map_or(0.0, |x| (x + 1.0 - area.right()).max(0.0));
    let down = if tall {
        caret.map_or(0.0, |line| (line.rect.bottom() - area.bottom()).max(0.0))
    } else {
        -((area.height - text_height) / 2.0).max(0.0)
    };
    if across == 0.0 && down == 0.0 {
        return;
    }
    for line in lines {
        line.rect.x -= across;
        line.rect.y -= down;
        if let Some(caret) = &mut line.caret {
            *caret -= across;
        }
        for run in &mut line.runs {
            run.x -= across;
            run.baseline -= down;
        }
        for child in &mut line.boxes {
            child.translate(-across, -down);
        }
    }
}
