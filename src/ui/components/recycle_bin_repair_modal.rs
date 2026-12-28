//! "Check and repair Recycle Bin" modal: scan progress → review of hidden
//! data → delete confirmation → action progress → result.
//!
//! Index records without data are removed during the scan and only counted
//! here. Hidden data is recovered or deleted only from this modal, after the
//! user's choice; deletion always passes through a confirmation step.
//! Cancelling an action stops it before its next entry and still shows what
//! it completed.
//! The review list lives in `recycle_bin_repair_list`.
use crate::app::recycle_bin_repair_state::{RepairAction, RepairPhase};
use crate::app::state::ImageViewerApp;
use crate::infrastructure::windows::formatting::format_size;
use crate::infrastructure::windows::recycle_bin::repair::Skip;
use crate::ui::components::cleanup_modal_frame::{
    button_row, modal_frame, scroll_area_with_bar_space, secondary_button, title_label,
};
use crate::ui::theme;
use eframe::egui::{self, Color32, RichText, Vec2};
use rust_i18n::t;

const BACKDROP_ALPHA: u8 = 72;
/// A cancelled action can skip thousands of entries; this view repaints on
/// every pointer move.
const MAX_SHOWN_SKIPPED: usize = 50;
pub(super) const DELETE_FILL: Color32 = Color32::from_rgb(196, 43, 28);

pub fn render_recycle_bin_repair_modal(app: &mut ImageViewerApp, ctx: &egui::Context) {
    app.poll_recycle_bin_repair();
    if app.recycle_bin_repair_state.phase == RepairPhase::Idle {
        return;
    }
    let screen_rect = ctx.viewport_rect();
    backdrop(ctx, screen_rect);
    // ESC cancels: a running action stops before its next entry and still
    // reports what it completed; every other phase closes.
    if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        app.cancel_recycle_bin_repair();
        return;
    }
    match app.recycle_bin_repair_state.phase.clone() {
        RepairPhase::Scanning => {
            render_progress(app, ctx, screen_rect, t!("recycle_bin_repair.scanning"))
        }
        RepairPhase::Working(RepairAction::Recover) => {
            render_progress(app, ctx, screen_rect, t!("recycle_bin_repair.recovering"))
        }
        RepairPhase::Working(RepairAction::Delete) => {
            render_progress(app, ctx, screen_rect, t!("recycle_bin_repair.deleting"))
        }
        RepairPhase::Review => super::recycle_bin_repair_list::render_review(app, ctx, screen_rect),
        RepairPhase::ConfirmDelete => render_confirm_delete(app, ctx, screen_rect),
        RepairPhase::Done(action) => render_done(app, ctx, screen_rect, action),
        RepairPhase::Failed(message) => render_failed(app, ctx, screen_rect, &message),
        RepairPhase::Idle => {}
    }
}

/// Blocks interaction outside the modal; a click on it does nothing, so a
/// stray click never discards a review.
fn backdrop(ctx: &egui::Context, screen_rect: egui::Rect) {
    egui::Area::new(egui::Id::from("recycle_bin_repair_backdrop"))
        .fixed_pos(screen_rect.min)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            ui.set_min_size(screen_rect.size());
            let rect = ui.max_rect();
            ui.interact(rect, ui.id().with("interact"), egui::Sense::click());
            ui.painter()
                .rect_filled(rect, 0.0, Color32::from_black_alpha(BACKDROP_ALPHA));
        });
}

pub(super) fn body_label(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(
        RichText::new(text)
            .size(14.0)
            .color(theme::text_color(ui.ctx())),
    );
}

/// A filled, fixed-size primary button; `enabled` greys it out.
pub(super) fn filled_button(ui: &mut egui::Ui, text: &str, fill: Color32, enabled: bool) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        ui.add_sized(
            Vec2::new(190.0, 34.0),
            egui::Button::new(
                RichText::new(text)
                    .size(14.0)
                    .strong()
                    .color(Color32::WHITE),
            )
            .fill(fill),
        )
    })
    .inner
    .clicked()
}

fn render_progress(
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    screen_rect: egui::Rect,
    label: impl Into<String>,
) {
    let label = if app.recycle_bin_repair_state.is_cancelling() {
        t!("recycle_bin_repair.cancelling").to_string()
    } else {
        label.into()
    };
    let mut cancel = false;
    modal_frame(ctx, screen_rect, 130.0, |ui| {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(18.0));
            ui.add_space(10.0);
            ui.label(
                RichText::new(label)
                    .size(17.0)
                    .strong()
                    .color(theme::text_color(ui.ctx())),
            );
        });
        ui.add_space(16.0);
        button_row(ui, |ui| {
            cancel = secondary_button(ui, &t!("recycle_bin_repair.cancel"));
        });
    });
    if cancel {
        app.cancel_recycle_bin_repair();
    }
}

fn render_confirm_delete(app: &mut ImageViewerApp, ctx: &egui::Context, screen_rect: egui::Rect) {
    let (count, size) = app.recycle_bin_repair_state.selection_totals();
    let (mut confirm, mut back) = (false, false);
    modal_frame(ctx, screen_rect, 170.0, |ui| {
        title_label(ui, t!("recycle_bin_repair.title"));
        body_label(
            ui,
            t!(
                "recycle_bin_repair.confirm_delete",
                count = count,
                size = format_size(size)
            ),
        );
        ui.add_space(16.0);
        button_row(ui, |ui| {
            confirm = filled_button(
                ui,
                &t!("recycle_bin_repair.confirm_button"),
                DELETE_FILL,
                true,
            );
            ui.add_space(12.0);
            back = secondary_button(ui, &t!("recycle_bin_repair.back"));
        });
    });
    if confirm {
        app.delete_recycle_bin_selection();
    } else if back {
        app.back_to_recycle_bin_repair_review();
    }
}

fn skip_label(reason: Skip) -> String {
    match reason {
        Skip::NoLongerHidden => t!("recycle_bin_repair.skip.no_longer_hidden"),
        Skip::DeletePending => t!("recycle_bin_repair.skip.delete_pending"),
        Skip::Failed => t!("recycle_bin_repair.skip.failed"),
        Skip::Cancelled => t!("recycle_bin_repair.skip.cancelled"),
    }
    .to_string()
}

fn render_done(
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    screen_rect: egui::Rect,
    action: RepairAction,
) {
    let state = &app.recycle_bin_repair_state;
    let (completed, pending, all_skipped) = state.report.as_ref().map_or((0, 0, 0), |report| {
        (
            report.completed,
            report.pending_deletion,
            report.skipped.len(),
        )
    });
    let skipped: Vec<(String, String)> = state
        .report
        .iter()
        .flat_map(|report| &report.skipped)
        .take(MAX_SHOWN_SKIPPED)
        .map(|skipped| (skipped.name.clone(), skip_label(skipped.reason)))
        .collect();
    let more_skipped = all_skipped - skipped.len();
    let all_pending = completed == 0 && pending > 0 && pending == all_skipped;
    let has_remaining = !state.hidden.is_empty();
    let summary = match action {
        RepairAction::Recover => t!("recycle_bin_repair.recovered", count = completed),
        RepairAction::Delete => t!("recycle_bin_repair.deleted", count = completed),
    };
    let (mut back, mut close) = (false, false);
    let height = if pending > 0 { 320.0 } else { 200.0 };
    modal_frame(ctx, screen_rect, height, |ui| {
        title_label(ui, t!("recycle_bin_repair.title"));
        if action == RepairAction::Recover || !all_pending {
            body_label(ui, summary);
        }
        if pending > 0 {
            body_label(
                ui,
                t!("recycle_bin_repair.pending_deletion", count = pending),
            );
        }
        if !skipped.is_empty() {
            ui.add_space(10.0);
            if pending == 0 {
                body_label(ui, t!("recycle_bin_repair.skipped_title"));
            }
            scroll_area_with_bar_space(ui, 160.0, "recycle_bin_repair_skipped", |ui| {
                for (name, reason) in &skipped {
                    ui.label(
                        RichText::new(format!("{name} — {reason}"))
                            .size(13.0)
                            .color(theme::secondary_text_color(ui.ctx())),
                    );
                }
                if more_skipped > 0 {
                    ui.label(
                        RichText::new(t!("recycle_bin_repair.skipped_more", count = more_skipped))
                            .size(13.0)
                            .color(theme::secondary_text_color(ui.ctx())),
                    );
                }
            });
        }
        ui.add_space(16.0);
        button_row(ui, |ui| {
            close = secondary_button(ui, &t!("recycle_bin_repair.close"));
            if has_remaining {
                ui.add_space(12.0);
                back = secondary_button(ui, &t!("recycle_bin_repair.back"));
            }
        });
    });
    if close {
        app.close_recycle_bin_repair();
    } else if back {
        app.back_to_recycle_bin_repair_review();
    }
}

fn render_failed(
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    screen_rect: egui::Rect,
    message: &str,
) {
    let mut close = false;
    modal_frame(ctx, screen_rect, 150.0, |ui| {
        title_label(ui, t!("recycle_bin_repair.title"));
        body_label(ui, message);
        ui.add_space(16.0);
        button_row(ui, |ui| {
            close = secondary_button(ui, &t!("recycle_bin_repair.close"));
        });
    });
    if close {
        app.close_recycle_bin_repair();
    }
}
