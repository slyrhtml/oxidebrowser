//! Input meant for the page's forms, and the list a select drops down.

use egui::{Event, Id, Key, Modifiers, Pos2, Rect};
use oxide_engine::{ControlKind, Effect, Key as FormKey, NodeId};

use crate::{browser::Action, tabs::TabId};

use super::Ui;

/// An open list of a select's options.
pub(super) struct Menu {
    tab: TabId,
    /// The load it belongs to, since ids mean nothing on another page.
    generation: u64,
    select: NodeId,
    options: Vec<(NodeId, String)>,
    selected: Option<NodeId>,
    at: Pos2,
    /// Not closed by the click that opened it.
    fresh: bool,
}

/// Whether a focused control takes a key away from the page.
fn claims(kind: ControlKind, key: FormKey) -> bool {
    match key {
        _ if kind.is_text() => true,
        FormKey::Enter | FormKey::Space | FormKey::Escape => true,
        FormKey::Up | FormKey::Down => kind == ControlKind::Select,
        _ => false,
    }
}

fn form_key(key: Key) -> Option<FormKey> {
    Some(match key {
        Key::Backspace => FormKey::Backspace,
        Key::Delete => FormKey::Delete,
        Key::ArrowLeft => FormKey::Left,
        Key::ArrowRight => FormKey::Right,
        Key::ArrowUp => FormKey::Up,
        Key::ArrowDown => FormKey::Down,
        Key::Home => FormKey::Home,
        Key::End => FormKey::End,
        Key::Enter => FormKey::Enter,
        Key::Space => FormKey::Space,
        Key::Escape => FormKey::Escape,
        _ => return None,
    })
}

impl Ui {
    /// Does what a form asked for.
    pub(super) fn effect(
        &mut self,
        tab: TabId,
        effect: Effect,
        viewport: Rect,
        actions: &mut Vec<Action>,
    ) {
        match effect {
            Effect::None => {}
            Effect::Redraw => self.pages.invalidate(tab),
            Effect::Submit(submission) => {
                self.pages.invalidate(tab);
                actions.push(Action::Submit(submission));
            }
            Effect::Choose {
                select,
                options,
                selected,
            } => {
                self.pages.invalidate(tab);
                // The list hangs from the select, which now has focus.
                let at = self
                    .focused_rect(viewport)
                    .map_or(viewport.center(), |r| r.left_bottom());
                if let Some(state) = self.pages.state(tab) {
                    self.menu = Some(Menu {
                        tab,
                        generation: state.generation(),
                        select,
                        options,
                        selected,
                        at,
                        fresh: true,
                    });
                }
            }
            Effect::Refused(why) => self.browser.notice = Some(why.to_owned()),
        }
    }

    /// Sends the keyboard to the focused control, if the page has one.
    pub(super) fn form_keys(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        viewport: Rect,
        actions: &mut Vec<Action>,
    ) {
        let tab = self.browser.tabs.active().id;
        let Some(page) = self.pages.state_mut(tab).and_then(|s| s.page.as_mut()) else {
            return;
        };
        if page.focused().is_none() || self.menu.is_some() {
            return;
        }
        // The address bar or another part of the interface has taken over.
        let other = ui
            .ctx()
            .memory(|m| m.focused())
            .is_some_and(|f| f != response.id);
        if other {
            let effect = page.blur();
            self.effect(tab, effect, viewport, actions);
            return;
        }
        // Hold focus, so that Tab and the arrows stay with the page.
        response.request_focus();
        ui.ctx().memory_mut(|m| {
            m.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });

        let events = ui.input(|i| i.events.clone());
        for event in events {
            let Some(state) = self.pages.state_mut(tab) else {
                return;
            };
            let effect = match &event {
                Event::Text(text) | Event::Paste(text) => state
                    .page
                    .as_mut()
                    .map_or(Effect::None, |page| page.type_text(text)),
                Event::Key {
                    key: Key::Tab,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.command && !modifiers.ctrl => {
                    let effect = state.focus_next(modifiers.shift);
                    ui.input_mut(|i| i.consume_key(*modifiers, Key::Tab));
                    self.reveal = true;
                    effect
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.command && !modifiers.ctrl && !modifiers.alt => {
                    let (Some(key_for_form), Some(page)) = (form_key(*key), state.page.as_mut())
                    else {
                        continue;
                    };
                    let Some((_, kind)) = page.focused() else {
                        continue;
                    };
                    if !claims(kind, key_for_form) {
                        continue;
                    }
                    let modifiers: Modifiers = *modifiers;
                    ui.input_mut(|i| i.consume_key(modifiers, *key));
                    page.key(key_for_form)
                }
                _ => continue,
            };
            if effect == Effect::Redraw && !matches!(event, Event::Key { key: Key::Tab, .. }) {
                self.reveal = true;
            }
            let submitted = matches!(effect, Effect::Submit(_));
            self.effect(tab, effect, viewport, actions);
            if submitted {
                break;
            }
        }
    }

    /// Where the focused control is on screen.
    fn focused_rect(&self, viewport: Rect) -> Option<Rect> {
        let state = self.pages.state(self.browser.tabs.active().id)?;
        let (control, _) = state.page.as_ref()?.focused()?;
        let rect = state.rendered()?.control_rect(control)?;
        let zoom = self.browser.settings.zoom;
        let corner = Pos2::new(
            viewport.min.x + (rect.x - state.scroll[0]) * zoom,
            viewport.min.y + (rect.y - state.scroll[1]) * zoom,
        );
        Some(Rect::from_min_size(
            corner,
            egui::vec2(rect.width * zoom, rect.height * zoom),
        ))
    }

    /// Draws the open select list.
    pub(super) fn menu(&mut self, ui: &mut egui::Ui, viewport: Rect, actions: &mut Vec<Action>) {
        let tab = self.browser.tabs.active().id;
        let generation = self.pages.state(tab).map(|s| s.generation());
        let Some(menu) = self
            .menu
            .take()
            .filter(|m| m.tab == tab && Some(m.generation) == generation)
        else {
            return;
        };
        let mut chosen = None;
        let room = (viewport.bottom() - menu.at.y - 16.0).max(120.0);
        let shown = egui::Area::new(Id::new("select-menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(menu.at)
            .constrain_to(viewport)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(room.min(320.0))
                        .show(ui, |ui| {
                            for (option, label) in &menu.options {
                                let current = menu.selected == Some(*option);
                                if ui.selectable_label(current, label).clicked() {
                                    chosen = Some(*option);
                                }
                            }
                        });
                });
            });
        let escaped = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let outside = !menu.fresh && shown.response.clicked_elsewhere();
        if let Some(option) = chosen {
            let effect = self
                .pages
                .state_mut(tab)
                .and_then(|s| s.page.as_mut())
                .map_or(Effect::None, |page| page.choose(menu.select, option));
            self.effect(tab, effect, viewport, actions);
        } else if !escaped && !outside {
            self.menu = Some(Menu {
                fresh: false,
                ..menu
            });
        }
    }
}
