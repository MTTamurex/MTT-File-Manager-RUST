//! Header of the analyzer: identity of the analysed drive on the left, the
//! real state of the scan and the rescan action on the right.

use super::style::{self, ActionButton, CAPTION_SIZE, ICON_SIZE, TITLE_SIZE};
use crate::app::disk_analysis_state::{DiskAnalysisPhase, DiskAnalysisState};
use crate::infrastructure::windows::formatting::format_size;
use crate::ui::components::settings_ui::{paint_icon, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

const TILE_SIZE: f32 = 40.0;
const TILE_ICON_SIZE: f32 = 22.0;
const TILE_RADIUS: f32 = 8.0;

/// "SYSTEM (C:)", or just "C:" for a volume without a label.
pub(super) fn drive_title(letter: char, label: &str) -> String {
    let label = label.trim();
    if label.is_empty() {
        format!("{letter}:")
    } else {
        format!("{label} ({letter}:)")
    }
}

pub(super) fn render(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    let panel = egui::Panel::top(egui::Id::new("disk_analysis_header"))
        .show_separator_line(false)
        .frame(
            egui::Frame::NONE
                .fill(crate::ui::theme::effects::bar(
                    ui.ctx(),
                    ui.visuals().panel_fill,
                ))
                .inner_margin(egui::Margin::symmetric(16, 12)),
        )
        .show(ui, |ui| {
            if state.duplicates.snapshot_stale {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            t!("disk_analysis.dup_delete_snapshot_stale").to_string(),
                        )
                        .color(ui.visuals().warn_fg_color),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
            }
            let (title, subtitle) = identity_texts(state);
            egui::Sides::new().height(TILE_SIZE).shrink_left().show(
                ui,
                |ui| identity(ui, title, subtitle),
                |ui| actions(state, ui),
            );
        });
    let rect = panel.response.rect;
    style::hline(ui.painter(), rect.x_range(), rect.bottom() - 0.5, ui.ctx());
}

/// Title ("SYSTEM (C:)") and subtitle ("NTFS · 930.39 GB") of the drive.
fn identity_texts(state: &DiskAnalysisState) -> (String, Option<String>) {
    let drive = state
        .drive_letter
        .and_then(|letter| state.drives.iter().find(|d| d.letter == letter));
    let title = match (state.drive_letter, drive) {
        (Some(letter), Some(drive)) => drive_title(letter, &drive.label),
        (Some(letter), None) => drive_title(letter, ""),
        (None, _) => t!("disk_analysis.title").to_string(),
    };
    let subtitle =
        drive.map(|drive| format!("{} · {}", drive.file_system, format_size(drive.total_space)));
    (title, subtitle)
}

fn identity(ui: &mut egui::Ui, title: String, subtitle: Option<String>) {
    let colors = style::colors(ui.ctx());
    let (tile, _) = ui.allocate_exact_size(egui::Vec2::splat(TILE_SIZE), egui::Sense::hover());
    ui.painter()
        .rect_filled(tile, TILE_RADIUS, colors.icon_tile);
    paint_icon(
        ui.painter(),
        SettingsIcon::Drive,
        tile.center(),
        TILE_ICON_SIZE,
        colors.icon,
    );
    ui.add_space(4.0);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.add(
            egui::Label::new(
                egui::RichText::new(title)
                    .size(TITLE_SIZE)
                    .strong()
                    .color(colors.text),
            )
            .truncate(),
        );
        if let Some(subtitle) = subtitle {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(subtitle)
                        .size(CAPTION_SIZE)
                        .color(colors.secondary),
                )
                .truncate(),
            );
        }
    });
}

/// Right side, laid out right to left: rescan button, then the scan state.
fn actions(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    let colors = style::colors(ui.ctx());
    let letter = state.drive_letter;
    let fetching = state.phase == DiskAnalysisPhase::Fetching;
    let rescan = ActionButton::new(&t!("disk_analysis.rescan"))
        .icon(SettingsIcon::Refresh)
        .enabled(letter.is_some() && !fetching)
        .show(ui);
    if rescan.clicked() {
        if let Some(letter) = letter {
            state.request(letter);
        }
    }
    ui.add_space(10.0);

    ui.spacing_mut().item_spacing.x = 6.0;
    let status = |ui: &mut egui::Ui, text: String, color| {
        ui.label(
            egui::RichText::new(text)
                .size(CAPTION_SIZE + 0.5)
                .color(color),
        );
    };
    match state.phase {
        DiskAnalysisPhase::Fetching => {
            status(
                ui,
                t!("disk_analysis.loading").to_string(),
                colors.secondary,
            );
            ui.spinner();
        }
        DiskAnalysisPhase::Ready => {
            if let Some(elapsed) = state.fetch_elapsed {
                status(
                    ui,
                    t!(
                        "disk_analysis.scan_completed",
                        secs = format!("{:.2}", elapsed.as_secs_f64())
                    )
                    .to_string(),
                    colors.secondary,
                );
                style::inline_icon(ui, SettingsIcon::CheckCircle, ICON_SIZE, colors.success);
            }
        }
        DiskAnalysisPhase::Failed => {
            status(ui, t!("disk_analysis.failed").to_string(), colors.error);
            style::inline_icon(ui, SettingsIcon::Warning, ICON_SIZE, colors.error);
        }
        DiskAnalysisPhase::Idle => {}
    }
}

#[cfg(test)]
mod tests {
    use super::drive_title;

    #[test]
    fn drive_title_puts_the_letter_after_the_label() {
        assert_eq!(drive_title('C', "SYSTEM"), "SYSTEM (C:)");
        assert_eq!(drive_title('D', "  "), "D:");
        assert_eq!(drive_title('E', ""), "E:");
    }
}
