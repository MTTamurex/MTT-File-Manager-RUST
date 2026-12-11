//! Small pills that flag a setting's special state next to its title.

use super::style::BADGE_TEXT_SIZE;
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    Beta,
    Experimental,
    RequiresRestart,
}

impl Badge {
    fn label(self) -> String {
        match self {
            Self::Beta => t!("settings.about_status_beta").to_string(),
            Self::Experimental => t!("settings.badge_experimental").to_string(),
            Self::RequiresRestart => t!("settings.badge_requires_restart").to_string(),
        }
    }

    fn color(self, colors: &theme::SettingsColors) -> egui::Color32 {
        match self {
            Self::Beta | Self::Experimental => colors.warning,
            Self::RequiresRestart => colors.accent,
        }
    }
}

pub fn badge(ui: &mut egui::Ui, badge: Badge) {
    let colors = theme::settings_colors(ui.ctx());
    let color = badge.color(&colors);
    let galley = ui.painter().layout_no_wrap(
        badge.label(),
        egui::FontId::proportional(BADGE_TEXT_SIZE),
        color,
    );
    let padding = egui::vec2(8.0, 2.0);
    let (rect, response) =
        ui.allocate_exact_size(galley.size() + 2.0 * padding, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let fill = egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 34);
        ui.painter().rect_filled(rect, rect.height() / 2.0, fill);
        ui.painter().galley(rect.min + padding, galley, color);
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, ui.is_enabled(), badge.label())
    });
}
