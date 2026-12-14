//! The browser interface around the page: tab strip, toolbar and settings.

use egui::{
    Align, Align2, Color32, CornerRadius, Frame, Key, Margin, Modifiers, Panel, Pos2, Rect,
    Response, Sense, Shape, Stroke, StrokeKind, TextEdit, ThemePreference, Ui, Vec2,
    text::{CCursor, CCursorRange, LayoutJob, TextWrapping},
};

use crate::{
    browser::{Action, Browser},
    tabs::{NEW_TAB_URL, TabId},
    theme::{Palette, palette},
};

/// Interface state that is not browsing state.
#[derive(Debug, Default)]
pub struct Chrome {
    pub show_settings: bool,
    address: String,
    /// The tab and URL the address text was last filled from.
    synced: Option<(TabId, String)>,
    focus_address: bool,
}

pub struct ChromeOutput {
    pub actions: Vec<Action>,
    /// Area left for the page, in points.
    pub viewport: Rect,
}

#[derive(Clone, Copy)]
enum Icon {
    Back,
    Forward,
    Reload,
    Plus,
    Close,
    Settings,
}

impl Chrome {
    pub fn show(&mut self, ui: &mut Ui, browser: &mut Browser) -> ChromeOutput {
        let mut actions = Vec::new();
        self.shortcuts(ui.ctx(), &mut actions);
        let colors = palette(ui.ctx().theme());

        Panel::top("tabs")
            .exact_size(40.0)
            .show_separator_line(false)
            .frame(Frame::new().fill(colors.base).inner_margin(Margin {
                left: 8,
                right: 8,
                top: 6,
                bottom: 0,
            }))
            .show(ui, |ui| self.tab_strip(ui, browser, colors, &mut actions));

        Panel::top("toolbar")
            .exact_size(46.0)
            .frame(
                Frame::new()
                    .fill(colors.surface)
                    .inner_margin(Margin::symmetric(8, 7)),
            )
            .show(ui, |ui| self.toolbar(ui, browser, colors, &mut actions));

        let viewport = ui.available_rect_before_wrap();
        self.settings_window(ui.ctx(), browser, &mut actions);

        ChromeOutput { actions, viewport }
    }

    fn shortcuts(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        const COMMAND: Modifiers = Modifiers::COMMAND;
        let pressed = |modifiers, key| ctx.input_mut(|input| input.consume_key(modifiers, key));

        if pressed(COMMAND, Key::T) {
            actions.push(Action::NewTab);
            self.focus_address = true;
        }
        if pressed(COMMAND, Key::L) {
            self.focus_address = true;
        }
        if pressed(COMMAND, Key::Plus) || pressed(COMMAND, Key::Equals) {
            actions.push(Action::ZoomIn);
        }
        if pressed(COMMAND, Key::Minus) {
            actions.push(Action::ZoomOut);
        }
        if pressed(COMMAND, Key::Num0) {
            actions.push(Action::ZoomReset);
        }
        if pressed(COMMAND, Key::R) {
            actions.push(Action::Reload);
        }
        if pressed(COMMAND, Key::OpenBracket) || pressed(Modifiers::ALT, Key::ArrowLeft) {
            actions.push(Action::Back);
        }
        if pressed(COMMAND, Key::CloseBracket) || pressed(Modifiers::ALT, Key::ArrowRight) {
            actions.push(Action::Forward);
        }
        // The shifted form first: plain Ctrl+Tab would also match it.
        if pressed(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab) {
            actions.push(Action::CycleTab(-1));
        }
        if pressed(Modifiers::CTRL, Key::Tab) {
            actions.push(Action::CycleTab(1));
        }
        if pressed(COMMAND, Key::Comma) {
            self.show_settings = !self.show_settings;
        }
        const DIGITS: [Key; 8] = [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
            Key::Num8,
        ];
        for (index, key) in DIGITS.into_iter().enumerate() {
            if pressed(COMMAND, key) {
                actions.push(Action::SelectTabIndex(index));
            }
        }
    }

    fn tab_strip(
        &mut self,
        ui: &mut Ui,
        browser: &Browser,
        colors: Palette,
        actions: &mut Vec<Action>,
    ) {
        // Cmd+W needs the active tab, so it is handled here.
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::W)) {
            actions.push(Action::CloseTab(browser.tabs.active().id));
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let count = browser.tabs.len() as f32;
            let width = ((ui.available_width() - 34.0) / count - 2.0).clamp(36.0, 220.0);
            let active = browser.tabs.active().id;
            for tab in browser.tabs.iter() {
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::new(width, 34.0), Sense::click());
                let selected = tab.id == active;
                let fill = if selected {
                    colors.surface
                } else if response.hovered() {
                    colors.raised
                } else {
                    Color32::TRANSPARENT
                };
                let corners = CornerRadius {
                    nw: 9,
                    ne: 9,
                    sw: 0,
                    se: 0,
                };
                ui.painter().rect_filled(rect, corners, fill);
                if selected {
                    let mark = Rect::from_min_size(
                        rect.min + Vec2::new(12.0, 0.0),
                        Vec2::new((rect.width() - 24.0).max(0.0), 2.0),
                    );
                    ui.painter().rect_filled(mark, 1.0, colors.accent);
                }

                let title = browser.title(tab);
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::SelectableLabel,
                        true,
                        selected,
                        &title,
                    )
                });
                // Narrow tabs only offer to close the focused one.
                let closable = selected || width >= 90.0;
                let title_width = width - if closable { 40.0 } else { 16.0 };
                let color = if selected { colors.text } else { colors.muted };
                let mut job =
                    LayoutJob::simple_singleline(title, egui::FontId::proportional(13.0), color);
                job.wrap = TextWrapping::truncate_at_width(title_width.max(0.0));
                let galley = ui.painter().layout_job(job);
                let at = Pos2::new(rect.min.x + 10.0, rect.center().y - galley.size().y / 2.0);
                ui.painter().galley(at, galley, color);

                let mut close_clicked = false;
                if closable {
                    let close = Rect::from_center_size(
                        Pos2::new(rect.max.x - 16.0, rect.center().y),
                        Vec2::splat(20.0),
                    );
                    let close_response = ui.interact(close, ui.id().with(tab.id), Sense::click());
                    paint_button(
                        ui,
                        &close_response,
                        close,
                        Icon::Close,
                        true,
                        "Close tab",
                        colors,
                    );
                    close_clicked = close_response.clicked();
                }
                if close_clicked || response.middle_clicked() {
                    actions.push(Action::CloseTab(tab.id));
                } else if response.clicked() {
                    actions.push(Action::SelectTab(tab.id));
                }
            }
            if icon_button(ui, Icon::Plus, true, "New tab", colors).clicked() {
                actions.push(Action::NewTab);
                self.focus_address = true;
            }
        });
    }

    fn toolbar(
        &mut self,
        ui: &mut Ui,
        browser: &Browser,
        colors: Palette,
        actions: &mut Vec<Action>,
    ) {
        let tab = browser.tabs.active();
        let shown = (tab.id, tab.url().to_owned());
        if self.synced.as_ref() != Some(&shown) {
            self.address = if tab.url() == NEW_TAB_URL {
                String::new()
            } else {
                tab.url().to_owned()
            };
            self.synced = Some(shown);
        }

        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if icon_button(ui, Icon::Back, tab.can_go_back(), "Back", colors).clicked() {
                actions.push(Action::Back);
            }
            if icon_button(ui, Icon::Forward, tab.can_go_forward(), "Forward", colors).clicked() {
                actions.push(Action::Forward);
            }
            if icon_button(ui, Icon::Reload, true, "Reload", colors).clicked() {
                actions.push(Action::Reload);
            }
            ui.add_space(4.0);

            let width = (ui.available_width() - 36.0).max(40.0);
            let mut output = TextEdit::singleline(&mut self.address)
                .id(egui::Id::new("address"))
                .hint_text("Enter a web address or file path")
                .desired_width(width)
                .margin(Margin::symmetric(12, 6))
                .vertical_align(Align::Center)
                .show(ui);
            if std::mem::take(&mut self.focus_address) {
                output.response.request_focus();
                let end = self.address.chars().count();
                output
                    .state
                    .cursor
                    .set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(end))));
                output.state.store(ui.ctx(), output.response.id);
            }
            if output.response.lost_focus() {
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    actions.push(Action::Navigate(self.address.clone()));
                }
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    self.synced = None;
                }
            }

            if icon_button(ui, Icon::Settings, true, "Settings", colors).clicked() {
                self.show_settings = !self.show_settings;
            }
        });
    }

    fn settings_window(
        &mut self,
        ctx: &egui::Context,
        browser: &mut Browser,
        actions: &mut Vec<Action>,
    ) {
        egui::Window::new("Settings")
            .open(&mut self.show_settings)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::RIGHT_TOP, [-10.0, 92.0])
            .show(ctx, |ui| {
                ui.set_min_width(260.0);
                ui.label("Theme");
                ui.horizontal(|ui| {
                    let theme = &mut browser.settings.theme;
                    ui.selectable_value(theme, ThemePreference::System, "System");
                    ui.selectable_value(theme, ThemePreference::Light, "Light");
                    ui.selectable_value(theme, ThemePreference::Dark, "Dark");
                });
                ui.add_space(8.0);
                ui.checkbox(&mut browser.settings.reduced_motion, "Reduce motion");
                ui.checkbox(
                    &mut browser.settings.javascript,
                    "Run JavaScript (experimental)",
                )
                .on_hover_text("Applies to pages loaded from now on; reload this one");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label("Page zoom");
                    if ui.button("−").clicked() {
                        actions.push(Action::ZoomOut);
                    }
                    let percent = format!("{:.0}%", browser.settings.zoom * 100.0);
                    if ui.button(percent).on_hover_text("Reset zoom").clicked() {
                        actions.push(Action::ZoomReset);
                    }
                    if ui.button("+").clicked() {
                        actions.push(Action::ZoomIn);
                    }
                });
                ui.add_space(8.0);
                ui.weak("Settings are not saved between runs yet.");
            });
    }
}

fn icon_button(ui: &mut Ui, icon: Icon, enabled: bool, label: &str, colors: Palette) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.0), sense);
    paint_button(ui, &response, rect, icon, enabled, label, colors);
    response.on_hover_text(label)
}

/// Draws an icon button's background and vector glyph.
fn paint_button(
    ui: &Ui,
    response: &Response,
    rect: Rect,
    icon: Icon,
    enabled: bool,
    label: &str,
    colors: Palette,
) {
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    let painter = ui.painter();
    if enabled && (response.hovered() || response.has_focus()) {
        painter.rect_filled(rect, 8.0, colors.raised);
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            8.0,
            Stroke::new(1.5, colors.accent),
            StrokeKind::Inside,
        );
    }
    let color = if enabled {
        colors.text
    } else {
        colors.muted.gamma_multiply(0.45)
    };
    let stroke = Stroke::new(1.6, color);
    let c = rect.center();
    let at = |x: f32, y: f32| c + Vec2::new(x, y);
    let line = |points: Vec<Pos2>| painter.add(Shape::line(points, stroke));
    match icon {
        Icon::Back => {
            line(vec![at(2.5, -5.5), at(-3.0, 0.0), at(2.5, 5.5)]);
        }
        Icon::Forward => {
            line(vec![at(-2.5, -5.5), at(3.0, 0.0), at(-2.5, 5.5)]);
        }
        Icon::Reload => {
            let radius = 6.0;
            let arc: Vec<Pos2> = (0..=24)
                .map(|i| {
                    let angle = (20.0 + i as f32 * 300.0 / 24.0).to_radians();
                    at(radius * angle.cos(), radius * angle.sin())
                })
                .collect();
            let end = arc[arc.len() - 1];
            line(arc);
            line(vec![
                end + Vec2::new(-4.0, -0.5),
                end + Vec2::new(0.3, 0.2),
                end + Vec2::new(0.6, -4.2),
            ]);
        }
        Icon::Plus => {
            line(vec![at(-5.0, 0.0), at(5.0, 0.0)]);
            line(vec![at(0.0, -5.0), at(0.0, 5.0)]);
        }
        Icon::Close => {
            line(vec![at(-3.5, -3.5), at(3.5, 3.5)]);
            line(vec![at(-3.5, 3.5), at(3.5, -3.5)]);
        }
        Icon::Settings => {
            // Two sliders.
            for (y, knob) in [(-3.5, 2.5), (3.5, -2.5)] {
                line(vec![at(-6.5, y), at(6.5, y)]);
                painter.circle(at(knob, y), 2.4, colors.surface, stroke);
            }
        }
    }
}
