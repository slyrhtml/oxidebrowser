//! Oxide's colours and egui style: warm neutrals with a copper accent.

use egui::{Color32, CornerRadius, Stroke, Theme, Visuals};

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// Behind the tab strip.
    pub base: Color32,
    /// Toolbar and active tab.
    pub surface: Color32,
    /// Address field and hovered controls.
    pub raised: Color32,
    pub line: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
}

pub fn palette(theme: Theme) -> Palette {
    let rgb = Color32::from_rgb;
    match theme {
        Theme::Dark => Palette {
            base: rgb(0x16, 0x14, 0x13),
            surface: rgb(0x22, 0x1f, 0x1d),
            raised: rgb(0x2e, 0x2a, 0x27),
            line: rgb(0x3a, 0x35, 0x31),
            text: rgb(0xec, 0xe7, 0xe3),
            muted: rgb(0x9b, 0x92, 0x8b),
            accent: rgb(0xe0, 0x7a, 0x45),
        },
        Theme::Light => Palette {
            base: rgb(0xe9, 0xe4, 0xe0),
            surface: rgb(0xf8, 0xf6, 0xf4),
            raised: rgb(0xff, 0xff, 0xff),
            line: rgb(0xd6, 0xce, 0xc8),
            text: rgb(0x24, 0x1f, 0x1c),
            muted: rgb(0x6f, 0x66, 0x60),
            accent: rgb(0xb3, 0x52, 0x1f),
        },
    }
}

/// Installs Oxide's visuals for both themes.
pub fn install(ctx: &egui::Context, reduced_motion: bool) {
    for theme in [Theme::Dark, Theme::Light] {
        let p = palette(theme);
        let mut visuals = match theme {
            Theme::Dark => Visuals::dark(),
            Theme::Light => Visuals::light(),
        };
        visuals.panel_fill = p.surface;
        visuals.window_fill = p.surface;
        visuals.window_stroke = Stroke::new(1.0, p.line);
        visuals.extreme_bg_color = p.raised;
        visuals.override_text_color = Some(p.text);
        visuals.selection.bg_fill = p.accent.gamma_multiply(0.35);
        visuals.selection.stroke = Stroke::new(1.5, p.accent);
        for widget in [
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.corner_radius = CornerRadius::same(5);
        }
        ctx.set_visuals_of(theme, visuals);
    }
    ctx.all_styles_mut(|style| {
        style.animation_time = if reduced_motion { 0.0 } else { 0.1 };
        style.spacing.button_padding = egui::vec2(8.0, 4.0);
    });
}
