use crate::app::{drag_drop_state::PendingDragMoveConfirmation, ImageViewerApp};
use crate::ui::{components::copy_progress_panel::presentation, theme};
use eframe::egui;
use std::sync::atomic::Ordering;

pub(crate) fn pending(app: &ImageViewerApp) -> Option<&PendingDragMoveConfirmation> {
    app.pending_drag_move_confirmation.as_ref().filter(|p| {
        p.filesystem_preview
            && app
                .file_operation_state
                .copy_runtime
                .enabled
                .load(Ordering::Relaxed)
    })
}

/// File views handle raw navigation keys before the foreground area renders.
/// Reserve keyboard events for the dialog, including when no widget has focus.
pub(crate) fn take_keyboard(ctx: &egui::Context) -> Vec<egui::Event> {
    ctx.input_mut(|input| {
        input
            .events
            .extract_if(.., |event| {
                matches!(
                    event,
                    egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_)
                        | egui::Event::Ime(_)
                )
            })
            .collect()
    })
}

pub(super) fn show(
    ctx: &egui::Context,
    width: f32,
    pending: &PendingDragMoveConfirmation,
) -> (bool, bool) {
    let escape = presentation::consume_escape(ctx);
    let frame = egui::Frame::window(&ctx.global_style())
        .inner_margin(16)
        .corner_radius(8.)
        .fill(theme::effects::overlay(
            ctx,
            theme::settings_colors(ctx).sidebar,
        ));
    let content_height = (ctx.content_rect().height() - frame.total_margin().sum().y).max(0.);
    let modal = egui::Modal::new(egui::Id::new("mtt_drag_move_confirmation"))
        .backdrop_color(egui::Color32::from_black_alpha(super::BACKDROP_ALPHA))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width((width - 32.).max(120.));
            // The modal starts with its last measured size. Let it grow to fit
            // this request before deciding whether the content needs to scroll.
            ui.set_max_height(content_height);
            presentation::reserve_scrollbar(ui);
            egui::ScrollArea::vertical()
                .min_scrolled_height(0.)
                .show(ui, |ui| {
                    presentation::drag_move(
                        ui,
                        &pending.paths,
                        pending.preview_parent.as_deref(),
                        &pending.dest_folder,
                        presentation::Selection::default().with_snapshot(pending.preview.get()),
                    )
                })
                .inner
        });
    let (confirm, cancel) = modal.inner;
    (
        confirm,
        escape || cancel || modal.backdrop_response.clicked(),
    )
}

#[cfg(test)]
mod tests;
