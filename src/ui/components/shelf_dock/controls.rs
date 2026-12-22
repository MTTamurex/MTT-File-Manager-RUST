//! The header's small controls: icon buttons, the destination and the
//! drop hint.

use super::{paint_text, truncated};
use crate::ui::components::settings_ui::{paint_icon, SettingsIcon};
use crate::ui::theme::{self, SettingsColors};
use eframe::egui::{self, Rect, Sense, Vec2};
use rust_i18n::t;
use std::path::Path;

use super::header::{FONT_SIZE, ICON_SIZE, RADIUS};

/// A square icon-only button; `label` is its tooltip and accessible name.
/// The main action is filled with the accent while it is available.
pub(super) fn icon_button(
    ui: &mut egui::Ui,
    icon: SettingsIcon,
    label: &str,
    enabled: bool,
    primary: bool,
    side: f32,
    colors: &SettingsColors,
) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(side), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    if ui.is_rect_visible(rect) {
        let hovered = enabled && response.hovered();
        let (fill, color) = match (enabled, primary) {
            (false, _) => (
                egui::Color32::TRANSPARENT,
                colors.secondary.gamma_multiply(0.6),
            ),
            (true, true) => (
                if hovered {
                    colors.accent.gamma_multiply(0.85)
                } else {
                    colors.accent
                },
                theme::accent_text_color(ui.ctx()),
            ),
            (true, false) => (
                if hovered {
                    colors.control_hover
                } else {
                    egui::Color32::TRANSPARENT
                },
                colors.text,
            ),
        };
        ui.painter().rect_filled(rect, RADIUS, fill);
        paint_icon(ui.painter(), icon, rect.center(), ICON_SIZE, color);
    }
    response.on_hover_text(label)
}

/// Where Copy here puts the items: the active panel's folder, shortened to
/// its root and name when the whole path does not fit.
pub(super) fn destination_label(
    ui: &mut egui::Ui,
    path: &Path,
    max_width: f32,
    colors: &SettingsColors,
) {
    let font = egui::FontId::proportional(FONT_SIZE);
    let text_width = (max_width - ICON_SIZE - 6.0).max(0.0);
    let full = path.display().to_string();
    let fits = |text: &str| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), font.clone(), colors.text)
            .size()
            .x
            <= text_width
    };
    let text = if fits(&full) {
        full.clone()
    } else {
        compact_path(path).unwrap_or_else(|| full.clone())
    };
    let galley = truncated(ui, text, font, colors.text, text_width);
    let size = egui::vec2(ICON_SIZE + 6.0 + galley.size().x, ui.available_height());
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.on_hover_text(t!("shelf.destination", path = full));
    let icon_center = egui::pos2(rect.left() + ICON_SIZE / 2.0, rect.center().y);
    paint_icon(
        ui.painter(),
        SettingsIcon::FolderTransfer,
        icon_center,
        ICON_SIZE,
        colors.secondary,
    );
    paint_text(
        ui,
        Rect::from_min_max(
            egui::pos2(icon_center.x + ICON_SIZE / 2.0 + 6.0, rect.top()),
            rect.max,
        ),
        galley,
    );
}

/// `root\…\name`, so the destination folder's own name stays readable.
fn compact_path(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    let root = path.ancestors().last()?.display().to_string();
    let root = root.trim_end_matches(['\\', '/']);
    Some(format!("{root}\\…\\{name}"))
}

pub(super) fn hint(ui: &mut egui::Ui, text: &str, active: bool, colors: &SettingsColors) {
    let color = if active {
        colors.accent
    } else {
        colors.secondary
    };
    ui.label(egui::RichText::new(text).size(FONT_SIZE).color(color));
}

#[cfg(test)]
mod tests {
    use super::compact_path;
    use std::path::Path;

    #[test]
    fn a_long_destination_keeps_its_root_and_name() {
        assert_eq!(
            compact_path(Path::new(r"G:\Projects\Client\Transfer")).as_deref(),
            Some(r"G:\…\Transfer")
        );
        assert_eq!(
            compact_path(Path::new(r"\\server\share\folder\Transfer")).as_deref(),
            Some(r"\\server\share\…\Transfer")
        );
    }
}
