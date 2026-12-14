//! One frame of the whole interface, shared by the window and screenshot mode.

mod forms;

use std::time::Duration;

use egui::{Align2, Color32, CursorIcon, FontId, Id, Key, PointerButton, Pos2, Rect, Sense, Vec2};
use oxide_engine::{ControlKind, Effect, Target};
use oxide_gpu::PageView;

use crate::{
    browser::{Action, Browser},
    chrome::Chrome,
    gpu::PageLayer,
    loader::Waker,
    pages::Pages,
    tabs::{NEW_TAB_URL, TabId},
    theme,
};

/// Distance one arrow key press scrolls, in CSS pixels.
const LINE_SCROLL: f32 = 40.0;

/// The interface's state.
pub struct Ui {
    pub browser: Browser,
    pub chrome: Chrome,
    pub pages: Pages,
    /// Where the last frame wants the page drawn.
    view: Option<PageView>,
    /// The open list of a select.
    menu: Option<forms::Menu>,
    /// Scroll to the focused control on the next frame.
    reveal: bool,
}

impl Ui {
    pub fn new(wake: Waker) -> Self {
        Self {
            browser: Browser::default(),
            chrome: Chrome::default(),
            pages: Pages::new(wake),
            view: None,
            menu: None,
            reveal: false,
        }
    }

    pub fn run(&mut self, ctx: &egui::Context, input: egui::RawInput) -> egui::FullOutput {
        ctx.set_theme(self.browser.settings.theme);
        theme::install(ctx, self.browser.settings.reduced_motion);
        // Cmd +/- zooms the page, not the interface.
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
        self.pages.poll(&mut self.browser);
        self.pages.scripts = self.browser.settings.javascript;
        self.pages.sync(&mut self.browser);
        ctx.run_ui(input, |ui| {
            let output = self.chrome.show(ui, &mut self.browser);
            let mut actions = output.actions;
            let tab = self.browser.tabs.active().id;
            if let Some(wait) = self.pages.run_scripts(tab, &mut self.browser) {
                // Not so soon that a page of endless timers takes every moment.
                ui.ctx()
                    .request_repaint_after(wait.max(Duration::from_millis(4)));
            }
            self.viewport(ui, output.viewport, &mut actions);
            // What the input of this frame did to the page's scripts.
            if let Some(wait) = self.pages.run_scripts(tab, &mut self.browser) {
                ui.ctx()
                    .request_repaint_after(wait.max(Duration::from_millis(4)));
            }
            if !actions.is_empty() {
                for action in actions {
                    let reload = action == Action::Reload;
                    self.browser.apply(action);
                    if let Some(request) = self.browser.submitted.take() {
                        self.pages.submit(self.browser.tabs.active().id, request);
                    }
                    if reload {
                        let tab = self.browser.tabs.active();
                        self.pages.reload(tab.id, tab.source());
                    }
                }
                self.pages.sync(&mut self.browser);
                ui.ctx().request_repaint();
            }
        })
    }

    /// The page to draw under the interface, if there is one.
    pub fn page_layer<'a>(
        &'a mut self,
        renderer: &'a mut oxide_gpu::PageRenderer,
    ) -> Option<PageLayer<'a>> {
        let mut view = self.view?;
        let (fonts, rendered, state) = self.pages.drawable(self.browser.tabs.active().id)?;
        view.scroll = state.scroll;
        Some(PageLayer {
            renderer,
            fonts,
            list: &rendered.display,
            offsets: &state.offsets,
            view,
        })
    }

    fn viewport(&mut self, ui: &mut egui::Ui, rect: Rect, actions: &mut Vec<Action>) {
        self.view = None;
        let tab = self.browser.tabs.active().id;
        let zoom = self.browser.settings.zoom;
        let size = [rect.width() / zoom, rect.height() / zoom];
        if size[0] < 1.0 || size[1] < 1.0 {
            return;
        }
        if let Some(page) = self.pages.state_mut(tab).and_then(|s| s.page.as_mut()) {
            page.set_viewport(size);
        }
        self.pages
            .layout(tab, size, self.browser.settings.reduced_motion);

        let loading = self
            .pages
            .state(tab)
            .is_some_and(|s| s.loading || s.laying_out());
        let has_page = self
            .pages
            .state(tab)
            .is_some_and(|s| s.rendered().is_some());
        if !has_page {
            self.placeholder(ui, rect, loading);
            return;
        }
        let response = ui.interact(rect, Id::new("page"), Sense::click());
        // Forms take their keys before the page scrolls with what is left.
        self.form_keys(ui, &response, rect, actions);
        self.pages
            .layout(tab, size, self.browser.settings.reduced_motion);
        self.reveal_focus(tab, size);
        self.scroll_input(ui, &response, rect, size, zoom);

        let Some(state) = self.pages.state(tab) else {
            return;
        };
        let Some(rendered) = state.rendered() else {
            return;
        };
        let (scroll, offsets) = (state.scroll, &state.offsets);
        let point = response
            .hover_pos()
            .map(|pos| [(pos.x - rect.min.x) / zoom, (pos.y - rect.min.y) / zoom]);
        let target = point.and_then(|p| rendered.target_at(p, scroll, size, offsets));
        // What scripts are told was clicked.
        let node = point.and_then(|p| rendered.node_at(p, scroll, size, offsets));
        // A click made with the keyboard is not one on whatever the pointer
        // happens to rest over.
        let clicked = response.clicked_by(PointerButton::Primary);
        let mut hovered = None;
        let mut control = None;
        let mut follow = None;
        match target {
            Some(Target::Link(url)) => {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                let new_tab =
                    response.middle_clicked() || (clicked && ui.input(|i| i.modifiers.command));
                if new_tab || clicked {
                    follow = Some((url.clone(), new_tab));
                }
                hovered = Some(url.clone());
            }
            Some(Target::Control(node)) => {
                let kind = state.page.as_ref().and_then(|p| p.kind_of(node));
                if kind.is_some_and(ControlKind::is_text) {
                    ui.ctx().set_cursor_icon(CursorIcon::Text);
                }
                control = Some(node);
            }
            None => {}
        }
        if let Some((url, new_tab)) = follow {
            // A script may take a click on a link for itself. The middle button
            // makes no click.
            let allowed = !clicked
                || self
                    .pages
                    .state_mut(tab)
                    .and_then(|s| s.page.as_mut())
                    .is_none_or(|page| page.click_event(node));
            if allowed {
                actions.push(Action::FollowLink { url, new_tab });
            }
        } else if clicked && self.menu.is_none() {
            let effect = self
                .pages
                .state_mut(tab)
                .and_then(|s| s.page.as_mut())
                .map_or(Effect::None, |page| match control {
                    Some(control) => page.click_at(control, node.unwrap_or(control)),
                    None => {
                        page.click_event(node);
                        page.blur()
                    }
                });
            self.effect(tab, effect, rect, actions);
        }
        self.menu(ui, rect, actions);

        // Send what input changed to be laid out without waiting for a frame.
        self.pages
            .layout(tab, size, self.browser.settings.reduced_motion);
        let Some(state) = self.pages.state(tab) else {
            return;
        };
        let scale = ui.ctx().pixels_per_point();
        self.view = Some(PageView {
            origin: [rect.min.x * scale, rect.min.y * scale],
            size: [rect.width() * scale, rect.height() * scale],
            scale: scale * zoom,
            scroll: state.scroll,
        });

        let colors = theme::palette(ui.ctx().theme());
        let status = hovered
            .as_ref()
            .map(|url| url.as_str())
            .or(self.browser.notice.as_deref())
            .or(loading.then_some("Loading…"))
            .or_else(|| {
                let page = state.page.as_ref()?;
                // Say once, at the top, that something is missing.
                (state.scroll[1] == 0.0)
                    .then(|| page.notes.first().map(String::as_str))
                    .flatten()
            });
        if let Some(status) = status {
            bubble(ui, rect, status, colors);
        }
    }

    /// Brings the focused control into view after the keyboard moved to it.
    fn reveal_focus(&mut self, tab: TabId, size: [f32; 2]) {
        if !std::mem::take(&mut self.reveal) {
            return;
        }
        let Some(state) = self.pages.state_mut(tab) else {
            return;
        };
        let rect = state.page.as_ref().and_then(|page| {
            let (control, _) = page.focused()?;
            state.rendered()?.control_rect(control)
        });
        let Some(rect) = rect else {
            return;
        };
        let margin = 8.0;
        for (axis, (start, length)) in [(rect.x, rect.width), (rect.y, rect.height)]
            .into_iter()
            .enumerate()
        {
            let scroll = &mut state.scroll[axis];
            if start - margin < *scroll {
                *scroll = (start - margin).max(0.0);
            } else if start + length + margin > *scroll + size[axis] {
                *scroll = (start + length + margin - size[axis]).min(start);
            }
        }
    }

    /// Wheel, keyboard and scrollbar scrolling.
    fn scroll_input(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        rect: Rect,
        size: [f32; 2],
        zoom: f32,
    ) {
        let tab = self.browser.tabs.active().id;
        let Some(state) = self.pages.state_mut(tab) else {
            return;
        };
        let Some(content) = state
            .rendered()
            .map(|r| [r.display.width, r.display.height])
        else {
            return;
        };
        let max = [
            (content[0] - size[0]).max(0.0),
            (content[1] - size[1]).max(0.0),
        ];
        let before = state.scroll;

        if response.hovered() {
            let wheel = ui.input(|i| i.smooth_scroll_delta());
            let delta = [-wheel.x / zoom, -wheel.y / zoom];
            // A scrolling box under the pointer takes the wheel first.
            let inner = response.hover_pos().and_then(|pos| {
                let list = &state.rendered()?.display;
                let placements = list.placements(state.scroll, size, &state.offsets);
                let at = [
                    (pos.x - rect.min.x) / zoom + state.scroll[0],
                    (pos.y - rect.min.y) / zoom + state.scroll[1],
                ];
                list.scroller_at(at, delta, &placements, &state.offsets)
            });
            match inner {
                Some((node, limit)) if delta != [0.0, 0.0] => {
                    let offset = state.offsets.entry(node).or_default();
                    for axis in 0..2 {
                        offset[axis] = (offset[axis] + delta[axis]).clamp(0.0, limit[axis]);
                    }
                    ui.ctx().request_repaint();
                }
                _ => {
                    state.scroll[0] += delta[0];
                    state.scroll[1] += delta[1];
                }
            }
        }
        // Keys belong to the page unless something such as the address bar has
        // them.
        let free = ui
            .ctx()
            .memory(|m| m.focused())
            .is_none_or(|f| f == response.id);
        if free {
            ui.input(|i| {
                let page = size[1] * 0.9;
                let mut y = 0.0;
                for (key, step) in [
                    (Key::ArrowDown, LINE_SCROLL),
                    (Key::ArrowUp, -LINE_SCROLL),
                    (Key::PageDown, page),
                    (Key::PageUp, -page),
                    (Key::Space, if i.modifiers.shift { -page } else { page }),
                ] {
                    if i.key_pressed(key) && !i.modifiers.command && !i.modifiers.alt {
                        y += step;
                    }
                }
                state.scroll[1] += y;
                if i.key_pressed(Key::Home) {
                    state.scroll[1] = 0.0;
                }
                if i.key_pressed(Key::End) {
                    state.scroll[1] = max[1];
                }
            });
        }

        if max[1] > 0.0 {
            let track = Rect::from_min_max(Pos2::new(rect.max.x - 12.0, rect.min.y), rect.max);
            let bar = ui.interact(track, Id::new("scrollbar"), Sense::click_and_drag());
            let length = (rect.height() * size[1] / content[1]).max(28.0);
            let travel = (rect.height() - length).max(1.0);
            if (bar.dragged() || bar.clicked())
                && let Some(pointer) = bar.interact_pointer_pos()
            {
                let at = (pointer.y - rect.min.y - length / 2.0) / travel;
                state.scroll[1] = at * max[1];
            }
            let top = rect.min.y + travel * (state.scroll[1] / max[1]).clamp(0.0, 1.0);
            let thumb =
                Rect::from_min_size(Pos2::new(rect.max.x - 9.0, top), Vec2::new(6.0, length));
            let strength = if bar.hovered() || bar.dragged() {
                170
            } else {
                100
            };
            ui.painter()
                .rect_filled(thumb, 3.0, Color32::from_black_alpha(strength));
        }

        for (offset, max) in state.scroll.iter_mut().zip(max) {
            *offset = offset.clamp(0.0, max);
        }
        if state.scroll != before {
            ui.ctx().request_repaint();
        }
    }

    /// The new tab, loading and error screens.
    fn placeholder(&self, ui: &mut egui::Ui, rect: Rect, loading: bool) {
        let colors = theme::palette(ui.ctx().theme());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, colors.surface);
        let tab = self.browser.tabs.active();
        let error = self.pages.state(tab.id).and_then(|s| s.error.as_deref());
        let (title, detail) = if let Some(notice) = &self.browser.notice {
            ("Oxide", notice.as_str())
        } else if let Some(error) = error {
            ("This page could not be loaded", error)
        } else if loading {
            ("Loading…", tab.url())
        } else if tab.url() == NEW_TAB_URL {
            ("Oxide", "An independent browser, built from scratch.")
        } else {
            ("Oxide", tab.url())
        };
        let center = rect.center();
        painter.text(
            center - Vec2::new(0.0, 18.0),
            Align2::CENTER_CENTER,
            title,
            FontId::proportional(28.0),
            colors.text,
        );
        let galley = painter.layout(
            detail.to_owned(),
            FontId::proportional(14.0),
            colors.muted,
            (rect.width() - 40.0).max(100.0),
        );
        let at = Pos2::new(center.x - galley.size().x / 2.0, center.y + 8.0);
        painter.galley(at, galley, colors.muted);
    }
}

/// A status line in the lower left corner of the page.
fn bubble(ui: &egui::Ui, rect: Rect, text: &str, colors: theme::Palette) {
    let painter = ui.painter_at(rect);
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_owned(),
        FontId::proportional(12.0),
        colors.text,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() * 0.6).max(120.0));
    let galley = painter.layout_job(job);
    let size = galley.size() + Vec2::new(16.0, 8.0);
    let area = Rect::from_min_size(Pos2::new(rect.min.x + 6.0, rect.max.y - size.y - 6.0), size);
    painter.rect(
        area,
        6.0,
        colors.surface,
        egui::Stroke::new(1.0, colors.line),
        egui::StrokeKind::Inside,
    );
    painter.galley(area.min + Vec2::new(8.0, 4.0), galley, colors.text);
}

#[cfg(test)]
mod tests;
