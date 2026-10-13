//! Cleanup modal — review phase: age filter, the per-item review list,
//! delete mode and the confirmation button (the single confirmation point of
//! a cleanup run).

use crate::app::state::ImageViewerApp;
use crate::domain::cleanup::CleanupDeleteMode;
use eframe::egui::{self, Color32, RichText, Vec2};
use rust_i18n::t;

use crate::ui::components::cleanup_modal_frame::{
    button_row, chip, drive_title, modal_frame, secondary_button, title_label,
};
use crate::ui::components::cleanup_review_list::{render_list, ListActions};
use crate::ui::theme;

const PERMANENT_BUTTON_FILL: Color32 = Color32::from_rgb(170, 60, 60);

fn age_choice_label(hours: u64) -> String {
    match hours {
        24 => t!("cleanup.age_24h").to_string(),
        168 => t!("cleanup.age_7d").to_string(),
        other => format!("{other} h"),
    }
}

#[derive(Default)]
struct ReviewActions {
    confirm: bool,
    close: bool,
    mode_changed: bool,
    rescan_age: Option<u64>,
    list: ListActions,
}

pub(crate) fn render_review(
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    screen_rect: egui::Rect,
) {
    if app.cleanup_state.selection.is_empty() {
        render_review_empty(app, ctx, screen_rect);
        return;
    }

    let title = drive_title(app);
    let selected_count = app.cleanup_state.selection.selected_count();
    let selected_bytes = app.cleanup_state.selection.selected_bytes();
    let is_permanent = app.cleanup_state.delete_mode == CleanupDeleteMode::Permanent;
    let truncated = app.cleanup_state.scan_truncated;

    let mut actions = ReviewActions::default();
    modal_frame(ctx, screen_rect, 460.0, |ui| {
        title_label(ui, title);

        // Age filter row.
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t!("cleanup.age_filter_label").to_string())
                    .size(12.0)
                    .color(theme::secondary_text_color(ui.ctx())),
            );
            for choice in crate::app::cleanup_state::CLEANUP_AGE_CHOICES_HOURS {
                let selected = app.cleanup_state.age_hours == choice;
                if chip(ui, &age_choice_label(choice), selected).clicked() {
                    actions.rescan_age = Some(choice);
                }
            }
        });
        ui.add_space(6.0);

        if truncated {
            ui.label(
                RichText::new(t!("cleanup.truncated_note").to_string())
                    .size(12.0)
                    .italics()
                    .color(theme::secondary_text_color(ui.ctx())),
            );
            ui.add_space(4.0);
        }

        render_list(
            ui,
            &app.cleanup_state.selection,
            &app.cleanup_state.expanded_categories,
            &mut actions.list,
        );

        ui.add_space(10.0);

        // Delete mode: permanent by default, Recycle Bin opt-in.
        let mut recycle_checked = !is_permanent;
        if ui
            .checkbox(&mut recycle_checked, t!("cleanup.recycle_toggle"))
            .changed()
        {
            actions.mode_changed = true;
        }
        let mode_note = if is_permanent {
            t!("cleanup.permanent_note")
        } else {
            t!("cleanup.recycle_bin_note")
        };
        ui.label(
            RichText::new(mode_note.to_string())
                .size(12.0)
                .color(theme::secondary_text_color(ui.ctx())),
        );

        ui.add_space(12.0);

        // Footer: selection summary + buttons.
        let summary = t!(
            "cleanup.selected_summary",
            count = selected_count,
            size = crate::infrastructure::windows::formatting::format_size(selected_bytes)
        )
        .to_string();
        ui.label(
            RichText::new(summary)
                .size(13.0)
                .strong()
                .color(theme::text_color(ui.ctx())),
        );
        ui.add_space(10.0);
        button_row(ui, |ui| {
            let confirm_fill = if is_permanent {
                PERMANENT_BUTTON_FILL
            } else {
                theme::accent_color(ui.ctx())
            };
            // Exact size: a hover stroke must not grow the button (and card).
            let confirm = ui
                .add_enabled_ui(selected_count > 0, |ui| {
                    ui.add_sized(
                        Vec2::new(190.0, 34.0),
                        egui::Button::new(
                            RichText::new(t!("cleanup.clean_button").to_string())
                                .size(14.0)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(confirm_fill),
                    )
                })
                .inner;
            if confirm.clicked() {
                actions.confirm = true;
            }
            ui.add_space(12.0);
            if secondary_button(ui, &t!("cleanup.cancel")) {
                actions.close = true;
            }
        });
    });

    apply_review_actions(app, actions, is_permanent);
}

fn render_review_empty(app: &mut ImageViewerApp, ctx: &egui::Context, screen_rect: egui::Rect) {
    let mut close = false;
    let title = drive_title(app);
    modal_frame(ctx, screen_rect, 150.0, |ui| {
        title_label(ui, title);
        ui.label(
            RichText::new(t!("cleanup.no_candidates").to_string())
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

fn apply_review_actions(app: &mut ImageViewerApp, actions: ReviewActions, was_permanent: bool) {
    if actions.close {
        app.close_cleanup_modal();
        return;
    }
    if let Some(hours) = actions.rescan_age {
        app.set_cleanup_age_hours(hours);
        return;
    }
    if actions.mode_changed {
        let new_mode = if was_permanent {
            CleanupDeleteMode::RecycleBin
        } else {
            CleanupDeleteMode::Permanent
        };
        app.set_cleanup_delete_mode(new_mode);
        return;
    }
    if let Some(category) = actions.list.toggle_expand {
        app.cleanup_state.toggle_category_expanded(category);
    }
    if let Some((category, selected)) = actions.list.set_category {
        app.cleanup_state
            .selection
            .set_category_selected(category, selected);
    }
    if let Some((index, selected)) = actions.list.set_item {
        app.cleanup_state.selection.set_selected(index, selected);
    }
    if actions.confirm {
        app.confirm_cleanup();
    }
}
