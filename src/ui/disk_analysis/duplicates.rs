//! "Duplicates" tab: manual duplicate detection UI (plan section 7).
//!
//! The scan only starts on an explicit button press; progress and the final
//! report render from [`DuplicateSession`]. Explicit deletion is available only
//! in the comparison view, with validation and native Windows confirmations.

use super::style::{self, ActionButton};
use super::{attach_row_menu, paint_cell, HEADER_ROW_H, ROW_HEIGHT, TABLE_FONT_SIZE};
use crate::app::disk_analysis_duplicates::{DuplicatePhase, DuplicateReadMode, DuplicateReport};
use crate::app::disk_analysis_model::{AnalysisNode, DiskAnalysisModel, FileCategory};
use crate::app::disk_analysis_state::DiskAnalysisState;
use crate::infrastructure::windows::formatting::format_size;
use crate::ui::components::settings_ui::{self, SettingsIcon};
use eframe::egui;
use rust_i18n::t;
use std::sync::Arc;

mod details;
mod groups;
mod input;
mod members;
mod progress;
mod review;
mod summary;
#[cfg(test)]
mod tests;
use input::{activated, option_chosen, pointer_inside, reveal_focus};
use progress::{phase_label, render_progress};

pub fn render(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    let Some(model) = state.model.clone() else {
        ui.centered_and_justified(|ui| {
            ui.label(t!("disk_analysis.no_model").to_string());
        });
        return;
    };

    // Leave room for a full group header. Localized controls and validation
    // messages can take several lines, so measure the actual toolbar.
    let controls_id = ui.make_persistent_id("duplicate_controls");
    let height_id = controls_id.with(state.duplicates.is_running());
    let max_fixed =
        ui.available_height() - ui.spacing().item_spacing.y - 2.0 * style::COMPACT_HEIGHT;
    let height = ui
        .data(|d| d.get_temp::<f32>(height_id))
        .unwrap_or(2.0 * style::COMPACT_HEIGHT);
    let scroll_controls = height > max_fixed;
    let controls = |state: &mut DiskAnalysisState, ui: &mut egui::Ui| {
        // Keep input focus when the controls move into or out of the scroll area.
        let response = ui
            .scope_builder(egui::UiBuilder::new().id(controls_id), |ui| {
                render_controls(state, ui, &model);
            })
            .response;
        let measured = response.rect.height();
        ui.data_mut(|d| d.insert_temp(height_id, measured));
        if (measured > max_fixed) != scroll_controls {
            ui.ctx()
                .request_discard("duplicate search toolbar changed height");
        }
    };
    if !scroll_controls {
        controls(state, ui);
    }
    let scroll_id = if state.duplicates.is_running() {
        "duplicate_live_details"
    } else if state.duplicates.report.is_some() {
        "disk_analysis_dup_report_scroll"
    } else {
        "duplicate_idle"
    };
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt(scroll_id)
        .min_scrolled_height(0.0)
        .auto_shrink([false, false]);
    // A new search must show its summary and coverage warnings even if the
    // previous list was scrolled to the bottom.
    let last = ui.make_persistent_id("duplicate_scroll_view");
    let changed = ui.data_mut(|d| {
        let previous = d.get_temp_mut_or_default::<&'static str>(last);
        std::mem::replace(previous, scroll_id) != scroll_id
    });
    if changed {
        scroll = scroll.vertical_scroll_offset(0.0);
    }
    scroll.show(ui, |ui| {
        if scroll_controls {
            controls(state, ui);
        }
        render_results(state, ui, &model);
    });
}

fn render_results(
    state: &mut DiskAnalysisState,
    ui: &mut egui::Ui,
    model: &Arc<DiskAnalysisModel>,
) {
    if state.duplicates.is_running() {
        ui.add_space(4.0);
        render_progress(state, ui, model);
        return;
    }

    match state.duplicates.report.clone() {
        Some(report) => {
            state.duplicates.review.bind_report(&report);
            ui.spacing_mut().item_spacing.y = 6.0;
            summary::render(ui, &report);
            let stats = &report.stats;
            details::warnings(
                ui,
                stats.inaccessible,
                stats.changed_during_read,
                stats.skipped_unavailable,
            );
            let compare = if report.groups.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(t!("disk_analysis.dup_none"))
                            .color(style::colors(ui.ctx()).secondary),
                    );
                });
                None
            } else {
                groups::render(state, ui, model, &report)
            };
            review::render(state, ui, model, &report, compare);
        }
        None => render_no_report(state, ui),
    }
}

/// Compact state below the controls when there is no report: not started
/// yet, or the last scan ended without one (cancelled, failed).
fn render_no_report(state: &DiskAnalysisState, ui: &mut egui::Ui) {
    let colors = style::colors(ui.ctx());
    ui.add_space(10.0);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    style::hline(ui.painter(), rect.x_range(), rect.center().y, ui.ctx());
    ui.add_space(16.0);
    ui.vertical_centered(|ui| {
        let (icon, tint) = match state.duplicates.phase {
            DuplicatePhase::Failed => (SettingsIcon::Warning, colors.error),
            DuplicatePhase::Cancelled => (SettingsIcon::Info, colors.secondary),
            _ => (SettingsIcon::Copy, colors.secondary),
        };
        style::inline_icon(ui, icon, 20.0, tint);
        ui.add_space(4.0);
        if state.duplicates.phase == DuplicatePhase::Idle {
            ui.label(
                egui::RichText::new(t!("disk_analysis.dup_not_started").to_string())
                    .color(colors.secondary),
            );
        } else {
            phase_label(ui, state.duplicates.phase);
        }
    });
}

fn render_controls(
    state: &mut DiskAnalysisState,
    ui: &mut egui::Ui,
    model: &Arc<DiskAnalysisModel>,
) {
    let colors = style::colors(ui.ctx());
    if state.duplicates.is_running() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let cancel = ActionButton::new(&t!("disk_analysis.dup_cancel"))
                .icon(SettingsIcon::Close)
                .compact()
                .show(ui);
            if activated(&cancel) {
                state.duplicates.cancel();
                ui.ctx().request_repaint();
            }
            phase_label(ui, state.duplicates.phase);
        });
        return;
    }
    ui.scope(|ui| {
        style::use_compact_controls(ui);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(16.0, 8.0);
            read_mode_control(state, ui);
            min_size_control(state, ui);

            // Capture drive/model/subtree at start time (plan section 7).
            let valid_min_size = state.duplicates.min_size().is_some();
            let root = state.current_root().unwrap_or(model.root);
            let start = ActionButton::new(&t!("disk_analysis.dup_start"))
                .icon(SettingsIcon::Search)
                .primary()
                .compact()
                .enabled(valid_min_size)
                .show(ui);
            if activated(&start) {
                state.duplicates.start(model.clone(), root);
                ui.ctx().request_repaint();
            }
        });
    });
    if state.duplicates.min_size().is_none() {
        ui.label(
            egui::RichText::new(t!("disk_analysis.dup_invalid_min_size").to_string())
                .color(colors.error),
        );
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        style::inline_icon(ui, SettingsIcon::Info, 14.0, colors.secondary);
        ui.label(
            egui::RichText::new(t!("disk_analysis.dup_idle_hint").to_string())
                .size(style::CAPTION_SIZE + 0.5)
                .color(colors.secondary),
        );
    });
}

fn control_label(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).color(style::colors(ui.ctx()).secondary));
}

fn read_mode_label(mode: DuplicateReadMode) -> String {
    match mode {
        DuplicateReadMode::Conservative => t!("disk_analysis.dup_read_conservative"),
        DuplicateReadMode::Parallel => t!("disk_analysis.dup_read_parallel"),
    }
    .to_string()
}

fn read_mode_control(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        control_label(ui, &t!("disk_analysis.dup_read_mode"));
        let salt = "duplicate_read_mode";
        let id = ui.make_persistent_id(egui::IdSalt::new(salt));
        let response = egui::ComboBox::from_id_salt(salt)
            .popup_style(crate::ui::theme::stable_menu_rows.into())
            .selected_text(read_mode_label(state.duplicates.read_mode))
            .show_ui(ui, |ui| {
                for mode in [DuplicateReadMode::Conservative, DuplicateReadMode::Parallel] {
                    let option = ui.selectable_label(
                        state.duplicates.read_mode == mode,
                        read_mode_label(mode),
                    );
                    if option_chosen(ui, &option, id) {
                        state.duplicates.read_mode = mode;
                    }
                }
            })
            .response
            .on_hover_text(t!("disk_analysis.dup_read_hint").to_string());
        reveal_focus(&response);
    });
}

/// Byte count field with its unit inside the frame; the value is
/// interpreted exactly as before (bytes).
fn min_size_control(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        control_label(ui, &t!("disk_analysis.dup_min_size"));
        let colors = style::colors(ui.ctx());
        let unit = t!("disk_analysis.unit_bytes");
        let unit_galley = ui.painter().layout_no_wrap(
            unit.to_string(),
            egui::FontId::proportional(style::CAPTION_SIZE + 0.5),
            colors.secondary,
        );
        let response = settings_ui::text_field(
            ui,
            110.0 + unit_galley.size().x,
            egui::TextEdit::singleline(&mut state.duplicates.min_size_text)
                .margin(egui::Margin {
                    left: 8,
                    // Saturating: margins are i8 and a long unit must not overflow.
                    right: (unit_galley.size().x + 14.0).min(f32::from(i8::MAX)) as i8,
                    top: 2,
                    bottom: 2,
                })
                .vertical_align(egui::Align::Center),
        );
        reveal_focus(&response);
        let pos = egui::pos2(
            response.rect.right() - 8.0 - unit_galley.size().x,
            response.rect.center().y - unit_galley.size().y / 2.0,
        );
        ui.painter().galley(pos, unit_galley, colors.secondary);
    });
}

/// Resolve from the file name and the scanned category only. Native shell
/// lookups could touch unavailable files or start new background work.
fn file_icon(painter: &egui::Painter, center: egui::Pos2, size: f32, node: &AnalysisNode) {
    if let Some(texture) = crate::ui::icon_pack::file_texture(
        painter.ctx(),
        std::path::Path::new(&node.name),
        false,
        crate::domain::file_entry::IconSize::Small,
    ) {
        painter.image(
            texture.id(),
            egui::Rect::from_center_size(center, egui::Vec2::splat(size)),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    } else {
        let icon = match node.category {
            FileCategory::Video => SettingsIcon::Video,
            FileCategory::Images => SettingsIcon::Image,
            FileCategory::Audio => SettingsIcon::Audio,
            FileCategory::Archives => SettingsIcon::Archive,
            FileCategory::Code => SettingsIcon::Code,
            FileCategory::Documents => SettingsIcon::Document,
            FileCategory::System => SettingsIcon::Application,
            FileCategory::Other => SettingsIcon::File,
        };
        icon.paint_fallback(
            painter,
            center,
            size,
            style::colors(painter.ctx()).secondary,
        );
    }
}
