//! Shared layout for the Details column and sort criteria pickers.
use eframe::egui;
use rust_i18n::t;

pub(crate) mod criteria;

pub(crate) fn window(
    ctx: &egui::Context,
    id: egui::Id,
    title: String,
    opening: bool,
) -> egui::Window<'static> {
    let center = ctx.viewport_rect().center();
    let window = egui::Window::new(title)
        .frame(crate::ui::theme::effects::window_frame(ctx))
        .id(id)
        .collapsible(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(center)
        .default_width(340.0)
        .min_width(280.0)
        .max_width(440.0)
        .resizable(true);
    if opening {
        // Prevent the title-bar drag from restoring the old position on reopen.
        window.movable(false).current_pos(center)
    } else {
        window
    }
}

pub(crate) fn search(
    ui: &mut egui::Ui,
    query: &mut String,
    hint: &str,
    loaded: bool,
    failed: bool,
) -> egui::Response {
    let field = ui.add(
        egui::TextEdit::singleline(query)
            .desired_width(f32::INFINITY)
            .hint_text(hint),
    );
    if failed {
        ui.label(t!("column_headers.catalog_failed"));
    } else if !loaded {
        ui.spinner();
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
    }
    field
}

pub(crate) fn scroll() -> egui::ScrollArea {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .max_height(440.0)
}
