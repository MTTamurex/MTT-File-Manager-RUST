//! SHA-256 block: calculated only when the user asks; the result then sits
//! in a box with a copy button, and the title row offers to recalculate.

use super::link::link;
use super::section::title_row_with;
use super::style::{self, BODY_SIZE, RADIUS};
use crate::ui::components::settings_ui::{SettingsIcon, ToolButton};
use crate::ui::preview_panel::actions::PreviewPanelAction;
use eframe::egui::{self, RichText};
use rust_i18n::t;
use std::path::Path;

const HASH_SIZE: f32 = 12.5;
const BOX_PADDING_X: i8 = 12;
const BOX_PADDING_Y: i8 = 8;
const COPY_GAP: f32 = 8.0;

pub(crate) fn render(
    ui: &mut egui::Ui,
    path: &Path,
    status: Option<&Result<String, String>>,
    is_loading: bool,
) -> Option<PreviewPanelAction> {
    let colors = style::colors(ui.ctx());
    let title = style::field(t!("file_info.sha256"));
    let clicked = title_row_with(ui, SettingsIcon::ShieldCheck, &title, |ui| match status {
        Some(Ok(_)) => ToolButton::new(SettingsIcon::Refresh, &t!("file_info.sha256_recalculate"))
            .show(ui)
            .clicked(),
        Some(Err(_)) => link(
            ui,
            &t!("file_info.sha256_retry"),
            Some(SettingsIcon::ChevronRight),
        )
        .clicked(),
        None if is_loading => {
            ui.label(
                RichText::new(t!("file_info.calculating").to_string())
                    .size(BODY_SIZE)
                    .color(colors.secondary),
            );
            ui.spinner();
            false
        }
        None => link(
            ui,
            &t!("file_info.sha256_calculate"),
            Some(SettingsIcon::ChevronRight),
        )
        .clicked(),
    });

    match status {
        Some(Ok(hash)) => hash_box(ui, hash),
        Some(Err(_)) => {
            ui.label(
                RichText::new(t!("file_info.unavailable").to_string())
                    .size(BODY_SIZE)
                    .color(colors.secondary),
            );
        }
        None => {}
    }

    clicked.then(|| PreviewPanelAction::CalculateFileHash(path.to_path_buf()))
}

/// A SHA-256 digest (64 hex digits) on two even lines; anything else as is.
fn display_lines(hash: &str) -> String {
    if hash.len() == 64 && hash.is_ascii() {
        format!("{}\n{}", &hash[..32], &hash[32..])
    } else {
        hash.to_string()
    }
}

/// The digest in a recessed box with a copy button; clicking it copies too.
fn hash_box(ui: &mut egui::Ui, hash: &str) {
    let colors = style::colors(ui.ctx());
    let copy_tooltip = t!("file_info.sha256_copy");
    egui::Frame::new()
        .fill(colors.well)
        .stroke(egui::Stroke::new(1.0, colors.border))
        .corner_radius(RADIUS)
        .inner_margin(egui::Margin::symmetric(BOX_PADDING_X, BOX_PADDING_Y))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let text_width =
                    (ui.available_width() - ToolButton::ICON_BUTTON_WIDTH - COPY_GAP).max(1.0);
                let mut copy = false;
                ui.allocate_ui_with_layout(
                    egui::vec2(text_width, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(text_width);
                        let text = RichText::new(display_lines(hash))
                            .font(egui::FontId::monospace(HASH_SIZE))
                            .color(colors.text);
                        copy = ui
                            .add(egui::Label::new(text).wrap().sense(egui::Sense::click()))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(copy_tooltip.as_ref())
                            .clicked();
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    copy |= ToolButton::new(SettingsIcon::Copy, &copy_tooltip)
                        .show(ui)
                        .clicked();
                });
                if copy {
                    ui.ctx().copy_text(hash.to_string());
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::display_lines;

    #[test]
    fn digests_split_into_two_even_lines() {
        let digest = "a".repeat(32) + &"b".repeat(32);
        assert_eq!(
            display_lines(&digest),
            format!("{}\n{}", "a".repeat(32), "b".repeat(32))
        );
        assert_eq!(display_lines("short"), "short");
    }
}
