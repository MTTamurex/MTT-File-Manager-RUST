//! Minimize keeps operations running; Close cancels active jobs before hiding.
use super::CopyOperation;
use crate::ui::components::copy_progress_panel::presentation::decision_clicked;
use eframe::egui;
use rust_i18n::t;
use std::sync::Arc;

pub(super) const MINIMIZE_ID: &str = "copy_window_minimize";
const CLOSE_ID: &str = "copy_window_close";
const DISMISS_ID: &str = "copy_window_dismiss";

// A press is valid only for the same action and the same visible jobs on release.
pub(super) fn close_id(active: bool, jobs: &[(u64, Arc<CopyOperation>)]) -> egui::Id {
    let action = egui::Id::new(if active { CLOSE_ID } else { DISMISS_ID });
    jobs.iter().fold(action, |id, (job, _)| id.with(*job))
}

fn button(ui: &mut egui::Ui, id: egui::Id, tooltip: &str, legacy: bool) -> egui::Response {
    // Exact, identical sizes independent of font glyph metrics and padding.
    let (_, rect) = ui.allocate_space(egui::vec2(26.0, 20.0));
    let response = ui.interact(rect, id, egui::Sense::click());
    let minimize = id == egui::Id::new(MINIMIZE_ID);
    let visuals = ui.style().interact(&response);
    ui.painter().rect(
        rect,
        visuals.corner_radius,
        visuals.bg_fill,
        visuals.bg_stroke,
        egui::StrokeKind::Inside,
    );
    use crate::ui::components::settings_ui::{paint_icon, SettingsIcon};
    if legacy {
        let center = rect.center();
        let stroke = egui::Stroke::new(1.5, visuals.fg_stroke.color);
        if minimize {
            let offset = egui::vec2(4., 0.);
            ui.painter()
                .line_segment([center - offset, center + offset], stroke);
        } else {
            for direction in [-1., 1.] {
                let offset = egui::vec2(3.5, direction * 3.5);
                ui.painter()
                    .line_segment([center - offset, center + offset], stroke);
            }
        }
    } else {
        paint_icon(
            ui.painter(),
            if minimize {
                SettingsIcon::Minimize
            } else {
                SettingsIcon::Close
            },
            rect.center(),
            15.,
            visuals.fg_stroke.color,
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tooltip)
    });
    response.on_hover_text(tooltip)
}

pub(super) fn header(
    ui: &mut egui::Ui,
    heading: Option<&super::Heading>,
    active: bool,
    close: egui::Id,
    summary: impl FnOnce() -> Option<String>,
) -> (bool, bool) {
    let mut minimize = false;
    let mut close_clicked = false;
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let tooltip = if active {
                t!("copy_engine.cancel_and_close")
            } else {
                t!("copy_engine.dismiss")
            };
            let close = button(ui, close, &tooltip, heading.is_none());
            close_clicked = decision_clicked(ui, &close);
            let minimize_button = button(
                ui,
                egui::Id::new(MINIMIZE_ID),
                &t!("copy_engine.minimize"),
                heading.is_none(),
            );
            minimize = decision_clicked(ui, &minimize_button);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let Some(heading) = heading else {
                    if let Some(title) = summary() {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(title).text_style(egui::TextStyle::Button),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    }
                    return;
                };
                let title = heading.show(ui, !active);
                if active {
                    title.on_hover_ui(|ui| {
                        ui.label(&heading.title);
                        if let Some(summary) = summary() {
                            ui.label(summary);
                        }
                    });
                }
            });
        });
    });
    if heading.is_some() {
        super::super::presentation::divider(ui);
    } else {
        ui.separator();
    }
    (minimize, close_clicked)
}
