//! "Duplicates" tab: manual duplicate detection UI (plan section 7).
//!
//! The scan only starts on an explicit button press; progress and the final
//! report render from [`DuplicateSession`]. Explicit deletion is available only
//! in the comparison view, with validation and native Windows confirmations.

use super::style::{self, ActionButton};
use super::{
    analyzer_text_color, attach_row_menu, largest_items::weak_text, paint_cell, ROW_HEIGHT,
};
use crate::app::disk_analysis_duplicates::{DuplicatePhase, DuplicateReadMode, DuplicateReport};
use crate::app::disk_analysis_model::DiskAnalysisModel;
use crate::app::disk_analysis_state::DiskAnalysisState;
use crate::infrastructure::windows::formatting::format_size;
use crate::ui::components::settings_ui::{self, SettingsIcon};
use eframe::egui;
use rust_i18n::t;
use std::sync::Arc;

mod details;
mod progress;
mod review;
use progress::{phase_label, render_progress};

pub fn render(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    let Some(model) = state.model.clone() else {
        ui.centered_and_justified(|ui| {
            ui.label(t!("disk_analysis.no_model").to_string());
        });
        return;
    };

    render_controls(state, ui, &model);

    if state.duplicates.is_running() {
        ui.add_space(8.0);
        render_progress(state, ui, &model);
        return;
    }

    match state.duplicates.report.clone() {
        Some(report) => {
            state.duplicates.review.bind_report(&report);
            ui.add_space(8.0);
            render_report(state, ui, &model, &report);
            review::render(state, ui, &model, &report);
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
        style::inline_icon(ui, SettingsIcon::Copy, 20.0, colors.secondary);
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
            if ActionButton::new(&t!("disk_analysis.dup_cancel"))
                .icon(SettingsIcon::Close)
                .compact()
                .show(ui)
                .clicked()
            {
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
            if ActionButton::new(&t!("disk_analysis.dup_start"))
                .icon(SettingsIcon::Search)
                .primary()
                .compact()
                .enabled(valid_min_size)
                .show(ui)
                .clicked()
            {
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
        egui::ComboBox::from_id_salt("duplicate_read_mode")
            .selected_text(read_mode_label(state.duplicates.read_mode))
            .show_ui(ui, |ui| {
                for mode in [DuplicateReadMode::Conservative, DuplicateReadMode::Parallel] {
                    ui.selectable_value(
                        &mut state.duplicates.read_mode,
                        mode,
                        read_mode_label(mode),
                    );
                }
            })
            .response
            .on_hover_text(t!("disk_analysis.dup_read_hint").to_string());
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
        let pos = egui::pos2(
            response.rect.right() - 8.0 - unit_galley.size().x,
            response.rect.center().y - unit_galley.size().y / 2.0,
        );
        ui.painter().galley(pos, unit_galley, colors.secondary);
    });
}

fn render_report(
    state: &mut DiskAnalysisState,
    ui: &mut egui::Ui,
    model: &Arc<DiskAnalysisModel>,
    report: &Arc<DuplicateReport>,
) {
    let stats = report.stats;
    ui.horizontal_wrapped(|ui| {
        ui.label(
            egui::RichText::new(
                t!(
                    "disk_analysis.dup_summary",
                    groups = report.groups.len(),
                    recoverable = format_size(report.total_recoverable)
                )
                .to_string(),
            )
            .strong(),
        );
    });
    details::warnings(
        ui,
        stats.inaccessible,
        stats.changed_during_read,
        stats.skipped_unavailable,
    );

    egui::ScrollArea::vertical()
        .id_salt("disk_analysis_dup_report_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            details::render(ui, &stats, None, true);
            if report.groups.is_empty() {
                ui.label(t!("disk_analysis.dup_none").to_string());
                return;
            }
            for (group_idx, group) in report.groups.iter().enumerate() {
                let header_id = egui::Id::new("dup_group")
                    .with(group.logical_size)
                    .with(group.members.first().map(|m| m.idx).unwrap_or(0));
                let header = format!(
                    "{} \u{00D7} {} \u{2014} +{}{}",
                    group.members.len(),
                    format_size(group.logical_size),
                    format_size(group.recoverable),
                    if group.has_hardlinks {
                        " \u{1F517}"
                    } else {
                        ""
                    },
                );
                egui::CollapsingHeader::new(egui::RichText::new(header).strong())
                    .id_salt(header_id)
                    .icon(crate::ui::disclosure::collapsing_icon)
                    .show(ui, |ui| {
                        if ActionButton::new(&t!("disk_analysis.dup_compare"))
                            .compact()
                            .show(ui)
                            .clicked()
                            && state.duplicates.review.open_group(report, group_idx)
                        {
                            review::center_on_open(ui.ctx());
                        }
                        let total_w = ui.available_width();
                        for member in &group.members {
                            let resp = ui.allocate_response(
                                egui::vec2(total_w, ROW_HEIGHT),
                                egui::Sense::click(),
                            );
                            if resp.hovered() {
                                ui.painter().rect_filled(
                                    resp.rect,
                                    4.0,
                                    settings_ui::hover_fill(ui.ctx()),
                                );
                            }
                            paint_member_row(
                                ui.painter(),
                                resp.rect,
                                model,
                                member.idx,
                                total_w,
                                analyzer_text_color(ui),
                                weak_text(ui),
                            );
                            if resp.clicked() {
                                // Selecting a member highlights it in the treemap.
                                let idx = member.idx;
                                if model.nodes[idx as usize].is_dir {
                                    state.navigate_to(idx);
                                } else {
                                    state.reveal_file(idx);
                                }
                            }
                            attach_row_menu(state, ui, &resp, member.idx, true);
                        }
                    });
            }
        });
}

/// Member row inside a group: path + allocated size (physical footprint).
#[allow(clippy::too_many_arguments)]
fn paint_member_row(
    painter: &egui::Painter,
    rect: egui::Rect,
    model: &Arc<DiskAnalysisModel>,
    idx: u32,
    total_w: f32,
    text_color: egui::Color32,
    weak: egui::Color32,
) {
    let node = &model.nodes[idx as usize];
    let mut x = rect.left();
    let name_w = (total_w * 0.35).clamp(140.0, 320.0);
    let alloc_w = 90.0;

    paint_cell(painter, rect, &mut x, name_w, &node.name, false, text_color);
    paint_cell(
        painter,
        rect,
        &mut x,
        total_w - name_w - alloc_w,
        &model.path_of(idx),
        false,
        weak,
    );
    paint_cell(
        painter,
        rect,
        &mut x,
        alloc_w,
        &format_size(node.allocated_size),
        true,
        weak,
    );
}
