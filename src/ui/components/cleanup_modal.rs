//! Cleanup modal: scan progress → review/selection → delete progress → summary.
//!
//! Follows the app's modal skeleton (backdrop area + centered card, ESC to
//! cancel) used by the drag-move confirmation modal. This is the single
//! confirmation point for cleanup deletions — the shell operations run
//! silently, so nothing is deleted without passing through here.
//!
//! The review/selection phase lives in the sibling `cleanup_modal_review`
//! module; the shared card frame and widgets in `cleanup_modal_frame`.

use crate::app::state::ImageViewerApp;
use crate::domain::cleanup::CleanupPhase;
use eframe::egui::{self, Color32, RichText};
use rust_i18n::t;

use crate::ui::components::cleanup_modal_frame::{
    button_row, drive_title, modal_frame, scroll_area_with_bar_space, secondary_button, title_label,
};
use crate::ui::theme;

const BACKDROP_ALPHA: u8 = 72;
const MAX_SHOWN_SKIPPED: usize = 50;

/// Translates a worker skip reason into a localized label.
fn skip_reason_label(reason: &str) -> String {
    if let Some(code) = reason.strip_prefix("shell_error_") {
        return t!("cleanup.skip.shell_error", code = code).to_string();
    }
    match reason {
        "cancelled" => t!("cleanup.skip.cancelled").to_string(),
        "rejected" => t!("cleanup.skip.rejected").to_string(),
        "unavailable" => t!("cleanup.skip.unavailable").to_string(),
        "reparse_point" => t!("cleanup.skip.reparse_point").to_string(),
        "modified_since_scan" => t!("cleanup.skip.modified_since_scan").to_string(),
        "content_unverified" => t!("cleanup.skip.content_unverified").to_string(),
        "not_recyclable" => t!("cleanup.skip.not_recyclable").to_string(),
        "in_use" => t!("cleanup.skip.in_use").to_string(),
        "access_denied" => t!("cleanup.skip.access_denied").to_string(),
        other => other.to_string(),
    }
}

pub fn render_cleanup_modal(app: &mut ImageViewerApp, ctx: &egui::Context) {
    if app.cleanup_state.phase == CleanupPhase::Idle {
        return;
    }

    // Backdrop: blocks interaction outside the modal (see below for when a
    // click on it closes the modal).
    let mut close_from_backdrop = false;
    let screen_rect = ctx.viewport_rect();
    egui::Area::new(egui::Id::from("cleanup_modal_backdrop"))
        .fixed_pos(screen_rect.min)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            ui.set_min_size(screen_rect.size());
            let backdrop_rect = ui.max_rect();
            let response = ui.interact(
                backdrop_rect,
                ui.id().with("cleanup_modal_backdrop_interact"),
                egui::Sense::click(),
            );
            ui.painter().rect_filled(
                backdrop_rect,
                0.0,
                Color32::from_black_alpha(BACKDROP_ALPHA),
            );
            if response.clicked() {
                close_from_backdrop = true;
            }
        });
    // Backdrop click closes only while scanning (it cancels the scan); in the
    // review and details views a stray click must not discard them. ESC
    // closes in every phase. A confirmed run lives in the operations panel,
    // not here, so nothing in this modal can cancel it.
    let escape = ctx.input_mut(|input| input.consume_key(input.modifiers, egui::Key::Escape));
    if (close_from_backdrop && app.cleanup_state.is_working()) || escape {
        app.close_cleanup_modal();
        return;
    }

    match app.cleanup_state.phase.clone() {
        CleanupPhase::Scanning => render_scanning(app, ctx, screen_rect),
        CleanupPhase::Review => super::cleanup_modal_review::render_review(app, ctx, screen_rect),
        CleanupPhase::Completed => render_completed(app, ctx, screen_rect),
        CleanupPhase::Failed(message) => render_failed(app, ctx, screen_rect, &message),
        CleanupPhase::Idle => {}
    }
}

fn render_scanning(app: &mut ImageViewerApp, ctx: &egui::Context, screen_rect: egui::Rect) {
    let progress_snapshot = app
        .cleanup_state
        .scan_progress
        .lock()
        .map(|progress| (progress.entries_seen, progress.bytes_found))
        .unwrap_or((0, 0));

    modal_frame(ctx, screen_rect, 170.0, |ui| {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(18.0));
            ui.add_space(10.0);
            ui.label(
                RichText::new(t!("cleanup.scanning").to_string())
                    .size(17.0)
                    .strong()
                    .color(theme::text_color(ui.ctx())),
            );
        });
        ui.add_space(12.0);

        let summary = t!(
            "cleanup.scan_progress",
            count = progress_snapshot.0,
            size = crate::infrastructure::windows::formatting::format_size(progress_snapshot.1)
        )
        .to_string();
        ui.label(
            RichText::new(summary)
                .size(14.0)
                .color(theme::secondary_text_color(ui.ctx())),
        );
        ui.add_space(16.0);
        button_row(ui, |ui| {
            if secondary_button(ui, &t!("cleanup.cancel")) {
                // Cancel during a scan discards the run entirely (partial
                // results are never shown as a review list).
                app.close_cleanup_modal();
            }
        });
    });
}

fn render_completed(app: &mut ImageViewerApp, ctx: &egui::Context, screen_rect: egui::Rect) {
    // Borrowed, not cloned: the skipped list can hold thousands of entries
    // and this view repaints on every pointer move.
    let Some(summary) = app.cleanup_state.summary.as_ref() else {
        app.cleanup_state.reset();
        return;
    };

    let mut close = false;
    modal_frame(ctx, screen_rect, 240.0, |ui| {
        title_label(ui, t!("cleanup.done_title"));

        let size = crate::infrastructure::windows::formatting::format_size(summary.deleted_bytes);
        let headline = if summary.permanent {
            t!("cleanup.done_freed", size = size)
        } else {
            t!("cleanup.done_recycled_size", size = size)
        };
        ui.label(
            RichText::new(headline.to_string())
                .size(15.0)
                .strong()
                .color(theme::text_color(ui.ctx())),
        );
        ui.label(
            RichText::new(
                if summary.permanent {
                    t!("cleanup.done_deleted", count = summary.deleted_count)
                } else {
                    t!("cleanup.done_recycled_count", count = summary.deleted_count)
                }
                .to_string(),
            )
            .size(13.0)
            .color(theme::text_color(ui.ctx())),
        );
        if summary.aborted {
            ui.label(
                RichText::new(t!("cleanup.aborted_note").to_string())
                    .size(12.0)
                    .color(theme::secondary_text_color(ui.ctx()))
                    .italics(),
            );
        }
        if !summary.skipped.is_empty() {
            ui.add_space(8.0);
            ui.label(
                RichText::new(
                    t!("cleanup.done_skipped", count = summary.skipped.len()).to_string(),
                )
                .size(13.0)
                .color(theme::secondary_text_color(ui.ctx())),
            );
            scroll_area_with_bar_space(ui, 120.0, "cleanup_skipped_list", |ui| {
                for (index, (path, reason)) in summary.skipped.iter().enumerate() {
                    if index >= MAX_SHOWN_SKIPPED {
                        ui.label(
                            RichText::new(format!(
                                "… +{}",
                                summary.skipped.len() - MAX_SHOWN_SKIPPED
                            ))
                            .size(12.0)
                            .color(theme::secondary_text_color(ui.ctx())),
                        );
                        break;
                    }
                    let name = path
                        .rsplit(['\\', '/'])
                        .next()
                        .unwrap_or(path.as_str())
                        .to_string();
                    ui.label(
                        RichText::new(format!("• {name} — {}", skip_reason_label(reason)))
                            .size(12.0)
                            .color(theme::secondary_text_color(ui.ctx())),
                    );
                }
            });
        }
        ui.add_space(14.0);
        button_row(ui, |ui| {
            if secondary_button(ui, &t!("cleanup.close")) {
                close = true;
            }
        });
    });
    if close {
        app.close_cleanup_modal();
    }
}

fn render_failed(
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    screen_rect: egui::Rect,
    message: &str,
) {
    let mut close = false;
    let title = drive_title(app);
    modal_frame(ctx, screen_rect, 150.0, |ui| {
        title_label(ui, title);
        ui.label(
            RichText::new(message)
                .size(14.0)
                .color(theme::text_color(ui.ctx())),
        );
        ui.add_space(14.0);
        button_row(ui, |ui| {
            if secondary_button(ui, &t!("cleanup.close")) {
                close = true;
            }
        });
    });
    if close {
        app.close_cleanup_modal();
    }
}
