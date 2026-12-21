//! Cleanup modal: scan progress, review/selection and operation details.
//!
//! Review is the single confirmation point. Confirmed jobs run in the
//! operations panel, independently of this dialog.

use crate::app::{cleanup_state::CleanupState, state::ImageViewerApp};
use crate::domain::cleanup::CleanupPhase;
use eframe::egui::{self, vec2, RichText, Ui};
use rust_i18n::t;

use super::cleanup_modal_frame::{button_row, scroll_area_with_bar_space, secondary_button};
use super::cleanup_modal_review::{review_ui, ReviewActions};
use super::copy_progress_panel::presentation;
use super::settings_ui::{self, SettingsIcon, StatusVisual, Tone};
use crate::ui::fonts::layout::row_height;
use crate::ui::svg_icons::SvgIconManager;
use crate::ui::theme;

const MAX_SHOWN_SKIPPED: usize = 50;

#[cfg(test)]
mod tests;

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

    let drive = app.cleanup_state.drive_root.as_ref().map(|root| {
        let root = root.to_string_lossy();
        let drive = root.trim_end_matches(['\\', '/']);
        app.drive_state
            .disks
            .iter()
            .find(|(path, _)| {
                path.trim_end_matches(['\\', '/'])
                    .eq_ignore_ascii_case(drive)
            })
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| drive.to_owned())
    });
    let state = &app.cleanup_state;
    if state.phase == CleanupPhase::Completed && state.summary.is_none() {
        app.cleanup_state.reset();
        return;
    }
    let actions = dialog(
        ctx,
        state,
        drive.as_deref().unwrap_or_default(),
        &mut app.svg_icon_manager,
    );
    if actions.close {
        app.close_cleanup_modal();
    } else if state.phase == CleanupPhase::Review {
        actions.apply(app);
    }
}

fn dialog(
    ctx: &egui::Context,
    state: &CleanupState,
    drive: &str,
    icons: &mut SvgIconManager,
) -> ReviewActions {
    if presentation::consume_escape(ctx) {
        return ReviewActions {
            close: true,
            ..Default::default()
        };
    }
    // A held key must not toggle a checkbox repeatedly or reach the file
    // panels after this dialog closes.
    presentation::reserve_activation_keys(ctx);
    let phase = &state.phase;
    let colors = theme::settings_colors(ctx);
    let review = *phase == CleanupPhase::Review;
    let screen = ctx.content_rect().size();
    let cap = (screen - (screen * 0.04).min(egui::Vec2::splat(24.0))).max(egui::Vec2::splat(1.0));
    let frame = egui::Frame::new()
        .fill(theme::effects::overlay(ctx, colors.sidebar))
        .corner_radius(12)
        .stroke(egui::Stroke::new(1.0, colors.card_border));
    let id = egui::Id::new(("cleanup_dialog", std::mem::discriminant(phase)));
    let modal = egui::Modal::new(id).frame(frame).show(ctx, |ui| {
        ui.set_width(cap.x.min(if review { 900.0 } else { 540.0 }));
        ui.spacing_mut().item_spacing.y = 0.0;
        if review {
            ui.set_height(cap.y.min(670.0));
            return fitted_review(ui, state, drive, icons);
        }
        let mut close = header(ui, phase, drive, icons, cap.y < 520.0);
        // Keep the close/cancel row reachable even for a long error or summary.
        let body_height = (cap.y - ui.min_rect().height() - 80.0).max(1.0);
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(16, 14))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                scroll_area_with_bar_space(ui, body_height, "cleanup_status", |ui| match phase {
                    CleanupPhase::Scanning => render_scanning(state, ui),
                    CleanupPhase::Completed => render_completed(state, ui),
                    CleanupPhase::Failed(message) => {
                        ui.colored_label(colors.error, message);
                    }
                    _ => {}
                });
                ui.add_space(12.0);
                button_row(ui, |ui| {
                    let label = if state.is_working() {
                        t!("cleanup.cancel")
                    } else {
                        t!("cleanup.close")
                    };
                    close |= secondary_button(ui, &label);
                });
            });
        ReviewActions {
            close,
            ..Default::default()
        }
    });
    let mut actions = modal.inner;
    // A stray backdrop click must never discard a review or the details view.
    actions.close |= state.is_working() && modal.backdrop_response.clicked();
    actions
}

/// At high interface zoom even the minimum desktop window can have only
/// 400 × 260 logical points. Fit the contents and hit targets together;
/// the backdrop and the app's zoom remain in viewport coordinates.
fn fitted_review(
    ui: &mut Ui,
    state: &CleanupState,
    drive: &str,
    icons: &mut SvgIconManager,
) -> ReviewActions {
    let rect = ui.available_rect_before_wrap();
    // The header, notices and totals also grow with the selected UI font.
    let line = row_height(ui, 0.0, 12.5, 0.0);
    let minimum = vec2(640.0, 410.0).max(vec2(32.0, 21.0) * line);
    let scale = (rect.size() / minimum).min_elem();
    let mut contents = |ui: &mut Ui| {
        let compact = ui.available_height() < (24.0 * line).max(530.0);
        let close = header(ui, &state.phase, drive, icons, compact);
        let mut actions = review_ui(ui, state, compact);
        actions.close |= close;
        actions
    };
    if scale >= 1.0 {
        return contents(ui);
    }

    // ScrollArea checks the topmost *area* under the pointer for wheel input.
    // A transformed child Ui alone can receive clicks but not the wheel.
    let transform = egui::emath::TSTransform::new(rect.min.to_vec2(), scale);
    let local = transform.inverse() * rect;
    let area = egui::Area::new(ui.id().with("fit"))
        .order(ui.layer_id().order)
        .sense(egui::Sense::hover())
        .fixed_pos(local.min)
        .constrain_to(local)
        .fade_in(false);
    ui.ctx().set_sublayer(ui.layer_id(), area.layer());
    ui.ctx().set_transform_layer(area.layer(), transform);
    area.show(ui.ctx(), |ui| {
        ui.set_min_size(local.size());
        ui.set_max_size(local.size());
        ui.spacing_mut().item_spacing.y = 0.0;
        contents(ui)
    })
    .inner
}

fn header(
    ui: &mut Ui,
    phase: &CleanupPhase,
    drive: &str,
    icons: &mut SvgIconManager,
    compact: bool,
) -> bool {
    let colors = theme::settings_colors(ui.ctx());
    let margin = if compact {
        egui::Margin::symmetric(8, 6)
    } else {
        egui::Margin::symmetric(16, 12)
    };
    let title = if *phase == CleanupPhase::Completed {
        t!("cleanup.done_title")
    } else {
        t!("cleanup.title")
    };
    let height = row_height(ui, 0.0, 18.0, 0.0) + row_height(ui, 0.0, 13.0, 0.0);
    egui::Frame::new()
        .inner_margin(margin)
        .show(ui, |ui| {
            egui::Sides::new()
                .height(height.max(40.0))
                .shrink_left()
                .truncate()
                .show(
                    ui,
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        let (tile, _) =
                            ui.allocate_exact_size(egui::Vec2::splat(38.0), egui::Sense::hover());
                        ui.painter()
                            .rect_filled(tile, 8, settings_ui::accent_tint(ui.ctx()));
                        if let Some(icon) =
                            icons.get_icon(ui.ctx(), "broom", 24, colors.accent.to_array())
                        {
                            egui::Image::new(&icon).paint_at(ui, tile.shrink(7.0));
                        }
                        let title = egui::Label::new(
                            RichText::new(title).size(18.0).strong().color(colors.text),
                        )
                        .truncate();
                        if drive.is_empty() {
                            ui.add(title);
                        } else {
                            ui.vertical(|ui| {
                                ui.add(title);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(drive).size(13.0).color(colors.secondary),
                                    )
                                    .truncate(),
                                );
                            });
                        }
                    },
                    |ui| {
                        settings_ui::icon_button(ui, SettingsIcon::Close, &t!("cleanup.close"))
                            .clicked()
                    },
                )
                .1
        })
        .inner
}

fn render_scanning(state: &CleanupState, ui: &mut egui::Ui) {
    let progress_snapshot = state
        .scan_progress
        .lock()
        .map(|progress| (progress.entries_seen, progress.bytes_found))
        .unwrap_or((0, 0));

    settings_ui::status_message(
        ui,
        StatusVisual::Spinner,
        Tone::Accent,
        &t!("cleanup.scanning"),
        &t!(
            "cleanup.scan_progress",
            count = progress_snapshot.0,
            size = crate::infrastructure::windows::formatting::format_size(progress_snapshot.1)
        ),
    );
}

fn render_completed(state: &CleanupState, ui: &mut egui::Ui) {
    // Borrowed, not cloned: the skipped list can hold thousands of entries
    // and this view repaints on every pointer move.
    let Some(summary) = state.summary.as_ref() else {
        return;
    };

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
            RichText::new(t!("cleanup.done_skipped", count = summary.skipped.len()).to_string())
                .size(13.0)
                .color(theme::secondary_text_color(ui.ctx())),
        );
        scroll_area_with_bar_space(ui, 120.0, "cleanup_skipped_list", |ui| {
            for (index, (path, reason)) in summary.skipped.iter().enumerate() {
                if index >= MAX_SHOWN_SKIPPED {
                    ui.label(
                        RichText::new(format!("… +{}", summary.skipped.len() - MAX_SHOWN_SKIPPED))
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
}
