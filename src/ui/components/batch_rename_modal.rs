//! Horizontal batch rename dialog. Filesystem checks and execution stay in the app layer.

mod layout;
mod parameters;
mod preview;
mod reorder;
#[cfg(test)]
mod tests;
mod validation;

use super::settings_ui::{self, SettingsIcon};
use crate::app::batch_rename::{BatchRenameState, PreviewRow};
use crate::app::state::ImageViewerApp;
use crate::ui::theme;
use eframe::egui;
use std::path::Path;
use std::sync::Arc;

pub fn render_batch_rename_modal(app: &mut ImageViewerApp, ctx: &egui::Context) {
    let Some(mut state) = app.batch_rename_state.take() else {
        return;
    };
    if layout::backdrop(ctx) || escape_cancels_dialog(ctx, state.editing_text) {
        return;
    }

    let opening = !state.window_size_initialized;
    let (rows, checks) =
        state.live_preview(|source, name| app.network_location_rename_filename(source, name));
    if checks.has_targets {
        ctx.request_repaint_after(checks.poll_interval());
    }
    let confirming = state.confirming_preview.is_some();
    let mut waiting = checks.waiting_for_new_target;
    let mut apply = false;
    let result = layout::window(ctx, opening).show(ctx, |ui| {
        state.window_size_initialized = true;
        let (changed, submit, cancel) = contents(
            ui,
            &mut state,
            &rows,
            opening,
            waiting,
            confirming,
            |source, name| app.network_location_rename_filename(source, name),
        );

        if changed {
            state.invalidate_preview();
            ctx.request_repaint();
        }
        waiting |= changed;

        if confirming && !waiting && !checks.refreshing {
            // Review a fresh preview when the recheck changes the set of eligible files.
            apply = state.confirm_apply(&rows);
            ctx.request_repaint();
        }

        if submit {
            state.request_apply(&rows);
            ctx.request_repaint();
        }
        cancel
    });
    state.editing_text = result
        .as_ref()
        .is_some_and(|window| text_field_focused_in(ctx, window.response.layer_id));

    if !result.and_then(|response| response.inner).unwrap_or(false) {
        if apply {
            drop(state);
            app.apply_batch_rename(Arc::unwrap_or_clone(rows));
        } else {
            app.batch_rename_state = Some(state);
        }
    }
}

/// Only a field inside the dialog claims Escape. Focus left in the main window
/// when the dialog opened must not delay closing it.
fn text_field_focused_in(ctx: &egui::Context, layer: egui::LayerId) -> bool {
    ctx.text_edit_focused()
        && ctx
            .memory(|memory| memory.focused())
            .and_then(|id| ctx.read_response(id))
            .is_some_and(|response| response.layer_id == layer)
}

fn escape_cancels_dialog(ctx: &egui::Context, editing_text: bool) -> bool {
    // A popup (including the footer's status menu) or a text field handles
    // Escape before the dialog. egui clears text focus on Escape before any
    // widget runs, so the caller passes the previous frame's focus. A held key
    // must not then close the dialog on auto-repeat.
    !editing_text
        && !egui::Popup::is_any_open(ctx)
        && ctx.input(|input| {
            input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        pressed: true,
                        repeat: false,
                        ..
                    }
                )
            })
        })
}

fn contents(
    ui: &mut egui::Ui,
    state: &mut BatchRenameState,
    rows: &[PreviewRow],
    opening: bool,
    waiting: bool,
    confirming: bool,
    normalize: impl FnOnce(&Path, String) -> String,
) -> (bool, bool, bool) {
    ui.spacing_mut().scroll.floating = false;
    let colors = theme::settings_colors(ui.ctx());
    settings_ui::use_card_control_colors(ui, &colors);
    let item_spacing = ui.spacing().item_spacing.y;
    // Sections meet at their dividers.
    ui.spacing_mut().item_spacing.y = 0.0;
    let compact = layout::is_compact(ui);
    let close = layout::header(ui, state.sources.len(), compact);
    layout::divider(ui);

    let narrow_footer = ui.available_width() < 20.0 * layout::text_height(ui);
    let footer_height = layout::footer_height(ui, narrow_footer, compact);
    let body_height = (ui.available_height() - footer_height).max(0.0);
    let (left, right) = layout::panels(ui, body_height);
    let mut panel = |rect: egui::Rect, padding: egui::Vec2| {
        let mut panel = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(padding)));
        panel.set_clip_rect(ui.clip_rect().intersect(rect));
        panel.spacing_mut().item_spacing.y = item_spacing;
        if confirming {
            panel.disable();
        }
        panel
    };
    let padding = layout::padding(compact);
    let parameters_changed = parameters::render(
        &mut panel(left, egui::vec2(0.0, padding)),
        state,
        opening,
        normalize,
    );
    let table_changed = preview::render(
        &mut panel(right, egui::vec2(padding, padding)),
        state,
        rows,
        opening,
        parameters_changed,
    );
    let changed = parameters_changed || table_changed;

    layout::divider(ui);
    let summary = validation::Summary::from_rows(rows);
    let (submit, cancel, jump_to_row) = layout::footer(
        ui,
        &summary,
        waiting || changed || confirming,
        narrow_footer,
        compact,
    );
    if let Some(index) = jump_to_row {
        state.scroll_to_row = Some(index);
        ui.ctx().request_repaint();
    }
    (changed, submit, close || cancel)
}
