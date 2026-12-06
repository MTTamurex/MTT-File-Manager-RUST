//! Review phase of the Recycle Bin repair modal: what the scan repaired on
//! its own, the hidden data it found, and the recover/delete choice.
use super::recycle_bin_repair_modal::{body_label, filled_button, DELETE_FILL};
use crate::app::recycle_bin_repair_state::RecycleBinRepairState;
use crate::app::state::ImageViewerApp;
use crate::infrastructure::windows::formatting::{format_date, format_size};
use crate::ui::components::cleanup_modal_frame::{
    button_row, chip, modal_frame, secondary_button, title_label, SCROLLBAR_GUTTER,
};
use crate::ui::theme;
use eframe::egui::{self, RichText, Vec2};
use rust_i18n::t;

const LIST_HEIGHT: f32 = 260.0;
const ROW_HEIGHT: f32 = 24.0;

#[derive(Default)]
struct Actions {
    toggle: Option<usize>,
    select_all: Option<bool>,
    recover: bool,
    delete: bool,
    close: bool,
}

pub(super) fn render_review(
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    screen_rect: egui::Rect,
) {
    let state = &app.recycle_bin_repair_state;
    let (selected_count, selected_size) = state.selection_totals();
    let total_size: u64 = state.hidden.iter().map(|entry| entry.size).sum();
    let mut actions = Actions::default();
    let height = if state.hidden.is_empty() {
        170.0
    } else {
        520.0
    };
    modal_frame(ctx, screen_rect, height, |ui| {
        title_label(ui, t!("recycle_bin_repair.title"));
        body_label(
            ui,
            t!("recycle_bin_repair.bins_checked", count = state.bins),
        );
        if state.unreadable_bins > 0 {
            body_label(
                ui,
                t!(
                    "recycle_bin_repair.unreadable_bins",
                    count = state.unreadable_bins
                ),
            );
        }
        if state.orphan_records_removed > 0 {
            body_label(
                ui,
                t!(
                    "recycle_bin_repair.records_removed",
                    count = state.orphan_records_removed
                ),
            );
        }
        ui.add_space(8.0);
        if state.hidden.is_empty() {
            body_label(ui, t!("recycle_bin_repair.nothing_hidden"));
        } else {
            body_label(
                ui,
                t!(
                    "recycle_bin_repair.hidden_summary",
                    count = state.hidden.len(),
                    size = format_size(total_size)
                ),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if chip(ui, &t!("recycle_bin_repair.select_all"), false).clicked() {
                    actions.select_all = Some(true);
                }
                if chip(ui, &t!("recycle_bin_repair.select_none"), false).clicked() {
                    actions.select_all = Some(false);
                }
            });
            ui.add_space(4.0);
            render_list(ui, state, &mut actions);
            ui.add_space(6.0);
            body_label(
                ui,
                t!(
                    "recycle_bin_repair.selected",
                    count = selected_count,
                    size = format_size(selected_size)
                ),
            );
        }
        ui.add_space(12.0);
        button_row(ui, |ui| {
            if !state.hidden.is_empty() {
                let enabled = selected_count > 0;
                actions.delete = filled_button(
                    ui,
                    &t!("recycle_bin_repair.delete_button"),
                    DELETE_FILL,
                    enabled,
                );
                ui.add_space(12.0);
                actions.recover = filled_button(
                    ui,
                    &t!("recycle_bin_repair.recover_button"),
                    theme::accent_color(ui.ctx()),
                    enabled,
                );
                ui.add_space(12.0);
            }
            actions.close = secondary_button(ui, &t!("recycle_bin_repair.close"));
        });
    });
    apply(app, actions);
}

/// Only the visible rows are built: a bin can hide thousands of entries.
fn render_list(ui: &mut egui::Ui, state: &RecycleBinRepairState, actions: &mut Actions) {
    ui.scope(|ui| {
        // No fade of a scrollbar computed from the previous (taller) list.
        ui.style_mut().animation_time = 0.0;
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .max_height(LIST_HEIGHT)
            .auto_shrink([false, true])
            .id_salt("recycle_bin_repair_list")
            .show_rows(ui, ROW_HEIGHT, state.hidden.len(), |ui, range| {
                for index in range {
                    render_row(ui, state, index, actions);
                }
            });
    });
}

fn render_row(
    ui: &mut egui::Ui,
    state: &RecycleBinRepairState,
    index: usize,
    actions: &mut Actions,
) {
    let (Some(entry), Some(&selected)) = (state.hidden.get(index), state.selected.get(index))
    else {
        return;
    };
    let width = (ui.available_width() - SCROLLBAR_GUTTER).max(0.0);
    ui.allocate_ui_with_layout(
        Vec2::new(width, ROW_HEIGHT),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_size(Vec2::new(width, ROW_HEIGHT));
            let mut checked = selected;
            if ui.checkbox(&mut checked, "").changed() {
                actions.toggle = Some(index);
            }
            let name = if entry.is_dir {
                t!("recycle_bin_repair.folder_name", name = entry.name.as_str()).to_string()
            } else {
                entry.name.clone()
            };
            ui.label(
                RichText::new(name)
                    .size(13.0)
                    .color(theme::text_color(ui.ctx())),
            );
            let drive: String = entry.data.to_string_lossy().chars().take(2).collect();
            ui.label(
                RichText::new(format!(
                    "{drive}  ·  {}  ·  {}",
                    format_size(entry.size),
                    format_date(entry.modified_unix)
                ))
                .size(12.0)
                .color(theme::secondary_text_color(ui.ctx())),
            );
        },
    );
}

fn apply(app: &mut ImageViewerApp, actions: Actions) {
    if actions.close {
        app.close_recycle_bin_repair();
        return;
    }
    let state = &mut app.recycle_bin_repair_state;
    if let Some(index) = actions.toggle {
        if let Some(selected) = state.selected.get_mut(index) {
            *selected = !*selected;
        }
    }
    if let Some(selected) = actions.select_all {
        state.set_all(selected);
    }
    if actions.recover {
        app.recover_recycle_bin_selection();
    } else if actions.delete {
        app.confirm_recycle_bin_repair_delete();
    }
}
