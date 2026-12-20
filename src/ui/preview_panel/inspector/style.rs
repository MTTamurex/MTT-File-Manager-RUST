//! Type scale, spacing and theme colours of the details panel.

use crate::ui::theme;
use eframe::egui::{self, Color32};
use std::borrow::Cow;

// Type scale.
pub(crate) const NAME_SIZE: f32 = 15.0;
pub(crate) const SECTION_TITLE_SIZE: f32 = 13.5;
pub(crate) const BODY_SIZE: f32 = 13.0;
pub(crate) const CAPTION_SIZE: f32 = 12.0;
pub(crate) const HERO_SIZE: f32 = 26.0;
pub(crate) const HERO_UNIT_SIZE: f32 = 15.0;
pub(crate) const TILE_VALUE_SIZE: f32 = 15.0;

// Spacing.
pub(crate) const ROW_GAP: f32 = 6.0;
pub(crate) const BLOCK_GAP: f32 = 12.0;
pub(crate) const TITLE_GAP: f32 = 8.0;
pub(crate) const TILE_GAP: f32 = 8.0;

// Containers and icons.
pub(crate) const RADIUS: f32 = 8.0;
pub(crate) const HEADER_TILE_SIZE: f32 = 40.0;
pub(crate) const HEADER_ICON_SIZE: f32 = 22.0;
pub(crate) const SECTION_ICON_SIZE: f32 = 16.0;
pub(crate) const TILE_MIN_WIDTH: f32 = 96.0;

/// Colours of the active theme, shared with the settings window.
#[derive(Clone, Copy)]
pub(crate) struct Colors {
    pub text: Color32,
    pub secondary: Color32,
    pub accent: Color32,
    /// Small grouped values and the header icon square.
    pub tile: Color32,
    /// Tile surface while the pointer is over a clickable one.
    pub hover: Color32,
    /// Recessed surface behind previews and code.
    pub well: Color32,
    pub border: Color32,
    pub separator: Color32,
    pub warning: Color32,
    pub success: Color32,
    pub error: Color32,
}

pub(crate) fn colors(ctx: &egui::Context) -> Colors {
    let c = theme::settings_colors(ctx);
    // The panel shares the sidebar surface. Dark palettes raise tiles with a
    // lighter hover tone; light palettes tint them with the accent instead,
    // like the command palette's icon tile.
    let tile = match theme::current_palette(ctx) {
        Some(p) if !ctx.global_style().visuals.dark_mode => p.selection,
        _ => c.icon_tile,
    };
    Colors {
        text: c.text,
        secondary: c.secondary,
        accent: c.accent,
        tile,
        hover: c.control_hover,
        well: c.content,
        border: c.card_border,
        separator: c.separator,
        warning: c.warning,
        success: c.success,
        error: c.error,
    }
}

/// Field names are stored with a trailing colon for the old label column;
/// the two-column layout shows them without it.
pub(crate) fn field(text: Cow<'_, str>) -> String {
    text.trim_end_matches([':', '：']).trim_end().to_string()
}

/// Thin horizontal rule across the available width.
pub(crate) fn divider(ui: &mut egui::Ui) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    let color = colors(ui.ctx()).separator;
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        egui::Stroke::new(1.0, color),
    );
}

#[cfg(test)]
mod tests {
    use super::field;
    use crate::app::navigation_state::ThemeMode;
    use crate::ui::theme;
    use eframe::egui::{self, Color32};

    fn distance(a: Color32, b: Color32) -> u32 {
        [(a.r(), b.r()), (a.g(), b.g()), (a.b(), b.b())]
            .iter()
            .map(|&(x, y)| u32::from(x.abs_diff(y)))
            .sum()
    }

    #[test]
    fn tiles_previews_and_capacity_tracks_stand_out_from_the_details_panel() {
        for mode in [
            ThemeMode::DarkDeep,
            ThemeMode::GitHubDark,
            ThemeMode::SoftGraphite,
            ThemeMode::WarmIvory,
        ] {
            let ctx = egui::Context::default();
            theme::apply_theme_visuals(&ctx, mode);
            let panel = theme::palette::surface(&ctx, Color32::TRANSPARENT);
            let colors = super::colors(&ctx);
            let track = theme::drive_usage_background_color(&ctx);
            assert!(distance(colors.tile, panel) >= 15, "{mode:?} tile");
            assert!(distance(colors.well, panel) >= 15, "{mode:?} well");
            assert!(distance(track, panel) >= 15, "{mode:?} track");
        }
    }

    #[test]
    fn field_names_drop_their_trailing_colon() {
        assert_eq!(field("Type:".into()), "Type");
        assert_eq!(field("类型：".into()), "类型");
        assert_eq!(field("SSD".into()), "SSD");
    }
}
