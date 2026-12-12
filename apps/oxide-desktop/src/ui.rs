//! One frame of the whole interface, shared by the window and screenshot mode.

use crate::{browser::Browser, chrome::Chrome, tabs::NEW_TAB_URL, theme};

/// The interface's state.
#[derive(Default)]
pub struct Ui {
    pub browser: Browser,
    pub chrome: Chrome,
}

impl Ui {
    pub fn run(&mut self, ctx: &egui::Context, input: egui::RawInput) -> egui::FullOutput {
        ctx.set_theme(self.browser.settings.theme);
        theme::install(ctx, self.browser.settings.reduced_motion);
        ctx.run_ui(input, |ui| {
            let output = self.chrome.show(ui, &mut self.browser);
            self.viewport(ui, output.viewport);
            if !output.actions.is_empty() {
                for action in output.actions {
                    self.browser.apply(action);
                }
                ui.ctx().request_repaint();
            }
        })
    }

    /// Stand-in for the page until the engine is connected.
    fn viewport(&self, ui: &mut egui::Ui, rect: egui::Rect) {
        let colors = theme::palette(ui.ctx().theme());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, colors.surface);
        let url = self.browser.tabs.active().url();
        let (title, detail) = match &self.browser.notice {
            Some(notice) => ("Oxide", notice.as_str()),
            None if url == NEW_TAB_URL => ("Oxide", "An independent browser, built from scratch."),
            None => (url, "The Oxide engine is not connected yet."),
        };
        let center = rect.center();
        painter.text(
            center - egui::vec2(0.0, 18.0),
            egui::Align2::CENTER_CENTER,
            title,
            egui::FontId::proportional(28.0),
            colors.text,
        );
        painter.text(
            center + egui::vec2(0.0, 18.0),
            egui::Align2::CENTER_CENTER,
            detail,
            egui::FontId::proportional(14.0),
            colors.muted,
        );
    }
}
