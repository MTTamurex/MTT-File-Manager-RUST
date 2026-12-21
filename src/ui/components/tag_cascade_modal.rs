use crate::app::ImageViewerApp;
use crate::ui::theme;
use eframe::egui::{self, RichText};
use rust_i18n::t;

/// Confirms removing a parent tag's sub-tags from the selected files. Shown
/// only when unchecking would remove at least one sub-tag assignment.
pub fn render_tag_cascade_modal(app: &mut ImageViewerApp, ctx: &egui::Context) {
    let Some(pending) = &app.pending_tag_cascade else {
        return;
    };
    match show(ctx, &pending.tag_name, pending.sub_tag_assignments) {
        Some(true) => app.confirm_pending_tag_cascade(),
        Some(false) => app.cancel_pending_tag_cascade(),
        None => {}
    }
}

pub(super) fn show(ctx: &egui::Context, tag_name: &str, count: usize) -> Option<bool> {
    // The operations panel can resume in this same frame.
    if ctx.input_mut(|input| input.consume_key(input.modifiers, egui::Key::Escape)) {
        return Some(false);
    }

    let mut answer = None;
    egui::Window::new(t!("tags.cascade_title"))
        .frame(theme::effects::window_frame(ctx))
        .id(egui::Id::new("tag_cascade_confirm"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            ui.label(
                RichText::new(
                    t!("tags.cascade_message", name = tag_name, count = count).to_string(),
                )
                .color(ui.visuals().warn_fg_color),
            );
            ui.add_space(8.0);
            ui.label(
                RichText::new(t!("tags.cascade_files_safe").to_string())
                    .color(theme::secondary_text_color(ui.ctx())),
            );
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button(t!("tags.cascade_confirm")).clicked() {
                    answer = Some(true);
                }
                if ui.button(t!("tags.cascade_cancel")).clicked() {
                    answer = Some(false);
                }
            });
        });

    answer
}
