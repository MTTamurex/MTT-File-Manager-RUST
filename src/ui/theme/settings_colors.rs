//! Surfaces and semantic colours of the settings window, derived from the
//! active theme so every page shares them.

use eframe::egui::{Color32, Context};

#[derive(Clone, Copy, Debug)]
pub struct SettingsColors {
    /// Title bar and navigation sidebar.
    pub sidebar: Color32,
    /// Page area behind the setting cards.
    pub content: Color32,
    pub card: Color32,
    pub card_border: Color32,
    /// Divider between rows inside one card.
    pub separator: Color32,
    /// Background of the small square behind a setting's icon.
    pub icon_tile: Color32,
    pub icon: Color32,
    /// Fill of buttons, combo boxes and slider rails inside a card, and
    /// while hovered or pressed.
    pub control: Color32,
    pub control_hover: Color32,
    pub text: Color32,
    pub secondary: Color32,
    pub accent: Color32,
    /// Caution text and badges (experimental features, irreversible actions).
    pub warning: Color32,
    pub success: Color32,
    pub error: Color32,
}

pub fn settings_colors(ctx: &Context) -> SettingsColors {
    let dark = ctx.global_style().visuals.dark_mode;
    let accent = super::accent_color(ctx);
    let warning = if dark {
        Color32::from_rgb(255, 156, 92)
    } else {
        Color32::from_rgb(176, 82, 0)
    };
    let text = super::text_color(ctx);
    let secondary = super::secondary_text_color(ctx);
    let [sidebar, content, card, card_border, separator, icon_tile, control, control_hover] =
        match super::current_palette(ctx) {
            Some(p) => [
                p.surface,
                p.background,
                p.raised,
                p.border,
                mix(p.raised, p.border, 0.6),
                p.hover,
                p.hover,
                p.active,
            ],
            None if dark => [
                Color32::from_gray(43),
                Color32::from_gray(36),
                Color32::from_gray(48),
                Color32::from_gray(64),
                Color32::from_gray(58),
                Color32::from_gray(58),
                Color32::from_gray(62),
                Color32::from_gray(74),
            ],
            None => [
                Color32::from_gray(246),
                Color32::from_gray(240),
                Color32::WHITE,
                Color32::from_gray(222),
                Color32::from_gray(234),
                Color32::from_gray(238),
                Color32::from_gray(236),
                Color32::from_gray(224),
            ],
        };
    SettingsColors {
        sidebar,
        content,
        card,
        card_border,
        separator,
        icon_tile,
        icon: accent,
        control,
        control_hover,
        text,
        secondary,
        accent,
        warning,
        success: if dark {
            Color32::from_rgb(115, 215, 155)
        } else {
            Color32::from_rgb(24, 111, 64)
        },
        error: ctx.global_style().visuals.error_fg_color,
    }
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let channel = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(
        channel(a.r(), b.r()),
        channel(a.g(), b.g()),
        channel(a.b(), b.b()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::navigation_state::ThemeMode;

    fn distance(a: Color32, b: Color32) -> u32 {
        [(a.r(), b.r()), (a.g(), b.g()), (a.b(), b.b())]
            .iter()
            .map(|&(x, y)| u32::from(x.abs_diff(y)))
            .sum()
    }

    #[test]
    fn cards_controls_and_borders_stand_out_in_every_theme() {
        for mode in [
            ThemeMode::Light,
            ThemeMode::Dark,
            ThemeMode::DarkDeep,
            ThemeMode::GitHubDark,
            ThemeMode::SoftGraphite,
            ThemeMode::WarmIvory,
        ] {
            let ctx = Context::default();
            crate::ui::theme::apply_theme_visuals(&ctx, mode);
            let colors = settings_colors(&ctx);
            assert!(distance(colors.card, colors.content) >= 15, "{mode:?}");
            assert!(distance(colors.card_border, colors.card) >= 30, "{mode:?}");
            assert!(distance(colors.control, colors.card) >= 15, "{mode:?}");
            assert!(distance(colors.text, colors.card) >= 300, "{mode:?}");
            assert!(distance(colors.secondary, colors.card) >= 150, "{mode:?}");
            assert!(distance(colors.warning, colors.card) >= 150, "{mode:?}");
        }
    }
}
