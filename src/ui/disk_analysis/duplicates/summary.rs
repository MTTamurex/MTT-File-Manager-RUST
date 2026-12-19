//! Report totals and the disclosure for the existing diagnostic counters.
use super::*;
use crate::ui::disclosure;
use egui::{pos2, vec2, FontId, Sense, Stroke};

pub(super) fn render(ui: &mut egui::Ui, report: &DuplicateReport) {
    let colors = style::colors(ui.ctx());
    let id = ui.make_persistent_id("duplicate_search_details");
    let mut details =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    egui::Frame::new()
        .fill(colors.card)
        .stroke(Stroke::new(1.0, colors.card_border))
        .corner_radius(style::CONTROL_RADIUS)
        .inner_margin(egui::Margin::symmetric(12, 7))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(30.0, 5.0);
                let first = metric(
                    ui,
                    SettingsIcon::Copy,
                    report.groups.len().to_string(),
                    &t!("disk_analysis.dup_groups"),
                );
                let second = metric(
                    ui,
                    SettingsIcon::Drive,
                    t!(
                        "disk_analysis.dup_up_to",
                        size = format_size(report.total_recoverable)
                    )
                    .to_string(),
                    &t!("disk_analysis.dup_potential"),
                );
                if second.left() > first.right() {
                    ui.painter().vline(
                        (first.right() + second.left()) * 0.5,
                        first.shrink(2.0).y_range(),
                        Stroke::new(1.0, colors.card_border),
                    );
                }

                let label = t!("disk_analysis.dup_search_details");
                let galley = ui.painter().layout_no_wrap(
                    label.to_string(),
                    FontId::proportional(style::BODY_SIZE),
                    colors.text,
                );
                let width = galley.size().x + 34.0;
                ui.add_space((ui.available_size_before_wrap().x - width - 1.0).max(0.0));
                let (rect, response) =
                    ui.allocate_exact_size(vec2(width, style::COMPACT_HEIGHT), Sense::click());
                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                if activated(&response) {
                    details.toggle(ui);
                }
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::CollapsingHeader,
                        true,
                        details.is_open(),
                        label.as_ref(),
                    )
                });
                if response.hovered() {
                    ui.painter()
                        .rect_filled(rect, style::CONTROL_RADIUS, colors.control_hover);
                }
                if response.has_focus() {
                    settings_ui::paint_focus_outline(ui, rect, style::CONTROL_RADIUS);
                }
                disclosure::paint(
                    ui.painter(),
                    rect.left_center() + vec2(11.0, 0.0),
                    details.is_open(),
                    disclosure::SECTION_SIZE,
                    colors.secondary,
                );
                let pos = rect.left_center() + vec2(25.0, -galley.size().y * 0.5);
                ui.painter().galley(pos, galley, colors.text);
            });
            details.show_body_unindented(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.separator();
                details::counters(ui, &report.stats, None, true);
            });
        });
}

fn metric(ui: &mut egui::Ui, icon: SettingsIcon, value: String, label: &str) -> egui::Rect {
    let colors = style::colors(ui.ctx());
    let value = ui.painter().layout_no_wrap(
        value,
        FontId::proportional(style::TITLE_SIZE + 2.0),
        colors.text,
    );
    let label = ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::proportional(style::CAPTION_SIZE + 0.5),
        colors.secondary,
    );
    let size = vec2(
        28.0 + value.size().x.max(label.size().x),
        value.size().y + 1.0 + label.size().y,
    );
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        settings_ui::paint_icon(
            ui.painter(),
            icon,
            rect.left_center() + vec2(9.0, 0.0),
            18.0,
            colors.secondary,
        );
        let x = rect.left() + 28.0;
        ui.painter().galley(pos2(x, rect.top()), value, colors.text);
        ui.painter().galley(
            pos2(x, rect.bottom() - label.size().y),
            label,
            colors.secondary,
        );
    }
    rect
}
