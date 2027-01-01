//! Preview area: a titled row with the preview's own actions on the right
//! (regenerate thumbnail, open the full viewer) above a recessed surface
//! that takes the height of its content.

use super::section::title_row_with;
use super::style::{self, RADIUS};
use crate::ui::components::settings_ui::{SettingsIcon, ToolButton};
use crate::ui::preview_panel::actions::PreviewPanelAction;
use eframe::egui;
use rust_i18n::t;
use std::path::Path;

const WELL_PADDING: i8 = 8;

/// Title row, then `body` inside the preview surface.
pub(crate) fn show<R>(
    ui: &mut egui::Ui,
    icon: SettingsIcon,
    title: &str,
    add_actions: impl FnOnce(&mut egui::Ui) -> Option<PreviewPanelAction>,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> (Option<PreviewPanelAction>, R) {
    let action = title_row_with(ui, icon, title, add_actions);
    (action, well(ui, body))
}

/// Recessed surface for previewed content, as wide as the panel.
pub(crate) fn well<R>(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let colors = style::colors(ui.ctx());
    egui::Frame::new()
        .fill(colors.well)
        .stroke(egui::Stroke::new(1.0, colors.border))
        .corner_radius(RADIUS)
        .inner_margin(egui::Margin::same(WELL_PADDING))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui)
        })
        .inner
}

/// Recreates the thumbnail of `path` with the existing refresh action.
pub(crate) fn regenerate_button(
    ui: &mut egui::Ui,
    path: &Path,
    paused_video: bool,
) -> Option<PreviewPanelAction> {
    let tooltip = if paused_video {
        t!("inspector.use_paused_frame")
    } else {
        t!("inspector.regenerate_thumbnail")
    };
    ToolButton::new(SettingsIcon::Refresh, &tooltip)
        .show(ui)
        .clicked()
        .then(|| PreviewPanelAction::RefreshThumbnail(path.to_path_buf()))
}

/// Placeholder text inside the preview surface (loading, unavailable).
pub(crate) fn status(ui: &mut egui::Ui, text: &str, loading: bool) {
    let color = if loading {
        style::colors(ui.ctx()).secondary
    } else {
        style::colors(ui.ctx()).error
    };
    ui.horizontal(|ui| {
        if loading {
            ui.spinner();
        }
        ui.label(egui::RichText::new(text).color(color));
    });
}
