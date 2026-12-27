use super::index::{Destination, Entry, Results};
use crate::ui::components::settings_ui::{self, interaction::Control};
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

pub(super) fn show(
    ui: &mut egui::Ui,
    results: &Results,
    selected: usize,
    scroll: bool,
) -> Option<Destination> {
    let mut clicked = None;
    ui.push_id("settings_search_results", |ui| {
        super::content_scroll::show_with_selection(ui, |ui| {
            let heading = ui.heading(t!("settings.search_results"));
            let mut selection = scroll.then_some(heading.rect);
            ui.add_space(12.0);
            if results.iter().len() == 0 {
                settings_ui::hint(ui, &t!("search.no_results"));
            }
            for (i, entry) in results.iter().enumerate() {
                let hit = ui
                    .push_id((entry.destination.key, &entry.path), |ui| {
                        row(ui, entry, selected == i)
                    })
                    .inner;
                if hit.clicked() {
                    clicked = Some(entry.destination);
                }
                if scroll && selected == i {
                    selection = Some(if i == 0 {
                        heading.rect.union(hit.rect)
                    } else {
                        hit.rect
                    });
                }
                ui.add_space(4.0);
            }
            ((), selection)
        });
    });
    clicked
}

fn row(ui: &mut egui::Ui, entry: &Entry, selected: bool) -> egui::Response {
    let colors = theme::settings_colors(ui.ctx());
    let width = ui.available_width();
    let wrap = (width - 28.0).max(1.0);
    let title = ui.painter().layout(
        entry.title.clone(),
        egui::FontId::proportional(14.0),
        colors.text,
        wrap,
    );
    let path = ui.painter().layout(
        entry.path.clone(),
        egui::FontId::proportional(12.5),
        colors.secondary,
        wrap,
    );
    let size = egui::vec2(width, title.size().y + path.size().y + 24.0);
    let (rect, response) = Control::SidebarItem.allocate(ui, size);
    if ui.is_rect_visible(rect) {
        let fill = if selected {
            settings_ui::accent_tint(ui.ctx())
        } else if response.hovered() || response.has_focus() {
            settings_ui::hover_fill(ui.ctx())
        } else {
            colors.card
        };
        ui.painter().rect_filled(rect, 8.0, fill);
        let pos = rect.min + egui::vec2(14.0, 10.0);
        let below = pos + egui::vec2(0.0, title.size().y + 4.0);
        ui.painter().galley(pos, title, colors.text);
        ui.painter().galley(below, path, colors.secondary);
        if response.has_focus() {
            settings_ui::paint_focus_outline(ui, rect, 8.0);
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            response.enabled(),
            selected,
            format!("{} · {}", entry.title, entry.path),
        )
    });
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}
