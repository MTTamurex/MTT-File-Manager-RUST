//! Cleanup modal: scan progress, review and selection.
//!
//! Review is the single confirmation point. Confirmed jobs run in the
//! operations panel, independently of this dialog.

use crate::app::{cleanup_state::CleanupState, state::ImageViewerApp};
use crate::domain::cleanup::CleanupPhase;
use eframe::egui::{self, vec2, RichText, Ui};
use rust_i18n::t;

use super::cleanup_modal_frame::{button_row, scroll_area_with_bar_space, secondary_button};
use super::cleanup_modal_review::{review_ui, ReviewActions};
use super::cleanup_review_list::category_info;
use super::copy_progress_panel::presentation;
use super::settings_ui::{self, SettingsIcon};
use crate::ui::fonts::layout::row_height;
use crate::ui::svg_icons::SvgIconManager;
use crate::ui::theme;

mod scanning;
#[cfg(test)]
mod tests;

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
        if *phase == CleanupPhase::Scanning {
            return scanning::show(ui, state, drive, icons, cap.y);
        }
        let mut close = header(ui, drive, icons, cap.y < 520.0);
        // Keep the close row reachable even for a long error.
        let body_height = (cap.y - ui.min_rect().height() - 80.0).max(1.0);
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(16, 14))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                scroll_area_with_bar_space(ui, body_height, "cleanup_status", |ui| {
                    if let CleanupPhase::Failed(message) = phase {
                        ui.colored_label(colors.error, message);
                    }
                });
                ui.add_space(12.0);
                button_row(ui, |ui| {
                    close |= secondary_button(ui, &t!("cleanup.close"));
                });
            });
        ReviewActions {
            close,
            ..Default::default()
        }
    });
    let mut actions = modal.inner;
    // A stray backdrop click must never discard a review.
    actions.close |= state.is_working() && modal.backdrop_response.clicked();
    actions
}

fn fitted_review(
    ui: &mut Ui,
    state: &CleanupState,
    drive: &str,
    icons: &mut SvgIconManager,
) -> ReviewActions {
    // The header, notices and totals also grow with the selected UI font.
    let line = row_height(ui, 0.0, 12.5, 0.0);
    // The scan-limit notice can wrap to two lines above the file list.
    let notice_rows = if state.scan_truncated { 2.0 } else { 0.0 };
    let minimum = vec2(640.0, 410.0).max(vec2(32.0, 21.0 + notice_rows) * line);
    fitted(ui, minimum, |ui| {
        let compact = ui.available_height() < ((24.0 + notice_rows) * line).max(530.0);
        let close = header(ui, drive, icons, compact);
        let mut actions = review_ui(ui, state, compact);
        actions.close |= close;
        actions
    })
}

/// At high interface zoom even the minimum desktop window can have only
/// 400 × 260 logical points. Fit the contents and hit targets together;
/// the backdrop and the app's zoom remain in viewport coordinates.
fn fitted(
    ui: &mut Ui,
    minimum: egui::Vec2,
    contents: impl FnOnce(&mut Ui) -> ReviewActions,
) -> ReviewActions {
    let rect = ui.available_rect_before_wrap();
    let scale = (rect.size() / minimum).min_elem();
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

fn header(ui: &mut Ui, drive: &str, icons: &mut SvgIconManager, compact: bool) -> bool {
    let colors = theme::settings_colors(ui.ctx());
    let margin = if compact {
        egui::Margin::symmetric(8, 6)
    } else {
        egui::Margin::symmetric(16, 12)
    };
    let title = t!("cleanup.title");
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
                        let close =
                            settings_ui::icon_button(ui, SettingsIcon::Close, &t!("cleanup.close"));
                        settings_ui::interaction::clicked_inside(&close)
                    },
                )
                .1
        })
        .inner
}
