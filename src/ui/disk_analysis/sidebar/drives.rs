//! Compact list of the analysable drives: name, usage share, capacity bar
//! in the Appearance drive-usage colours, and used / total space.

use super::super::header::drive_title;
use super::super::style::{self, BODY_SIZE, CAPTION_SIZE};
use crate::app::disk_analysis_state::DiskAnalysisState;
use crate::infrastructure::windows::formatting::format_size;
use crate::ui::components::settings_ui::{self, paint_icon, SettingsIcon};
use eframe::egui;

const ROW_HEIGHT: f32 = 58.0;
const ROW_GAP: f32 = 4.0;
const RADIUS: f32 = 8.0;
const PAD_X: f32 = 10.0;
const PAD_TOP: f32 = 9.0;
const ICON: f32 = 14.0;
const BAR_HEIGHT: f32 = 5.0;

pub(super) fn render(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    let active_letter = state.drive_letter;
    let mut requested = None;
    for drive in &state.drives {
        if !drive.file_system.eq_ignore_ascii_case("NTFS")
            || crate::infrastructure::indexing_drives::is_disabled(drive.letter)
        {
            continue;
        }
        let used = drive.total_space.saturating_sub(drive.free_space);
        let fraction = if drive.total_space > 0 {
            used as f32 / drive.total_space as f32
        } else {
            0.0
        };
        let is_active = active_letter == Some(drive.letter);
        let title = drive_title(drive.letter, &drive.label);

        let response = ui.allocate_response(
            egui::vec2(ui.available_width(), ROW_HEIGHT),
            egui::Sense::click(),
        );
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Button, true, is_active, &title)
        });
        if ui.is_rect_visible(response.rect) {
            paint_row(
                ui,
                &response,
                is_active,
                &title,
                fraction,
                &format!("{} / {}", format_size(used), format_size(drive.total_space)),
            );
        }
        if response.clicked() && !is_active {
            requested = Some(drive.letter);
        }
        ui.add_space(ROW_GAP);
    }
    if let Some(letter) = requested {
        state.request(letter);
        ui.ctx().request_repaint();
    }
}

fn paint_row(
    ui: &egui::Ui,
    response: &egui::Response,
    is_active: bool,
    title: &str,
    fraction: f32,
    capacity: &str,
) {
    let colors = style::colors(ui.ctx());
    let painter = ui.painter();
    let rect = response.rect;
    if is_active {
        painter.rect(
            rect,
            RADIUS,
            settings_ui::accent_tint(ui.ctx()),
            egui::Stroke::new(1.0, colors.accent),
            egui::StrokeKind::Inside,
        );
    } else if response.hovered() {
        painter.rect_filled(rect, RADIUS, settings_ui::hover_fill(ui.ctx()));
    }
    if response.has_focus() {
        settings_ui::paint_focus_outline(ui, rect, RADIUS);
    }

    let content = rect.shrink2(egui::vec2(PAD_X, 0.0));
    let line_y = rect.top() + PAD_TOP + 8.0;
    let icon_color = if is_active {
        colors.accent
    } else {
        colors.secondary
    };
    paint_icon(
        painter,
        SettingsIcon::Drive,
        egui::pos2(content.left() + ICON / 2.0, line_y),
        ICON,
        icon_color,
    );

    let percent = painter.layout_no_wrap(
        format!("{:.0}%", fraction * 100.0),
        egui::FontId::proportional(CAPTION_SIZE),
        colors.secondary,
    );
    painter.galley(
        egui::pos2(
            content.right() - percent.size().x,
            line_y - percent.size().y / 2.0,
        ),
        percent.clone(),
        colors.secondary,
    );
    let name_left = content.left() + ICON + 7.0;
    let name = style::elided(
        painter,
        title,
        egui::FontId::proportional(BODY_SIZE),
        colors.text,
        content.right() - percent.size().x - 8.0 - name_left,
    );
    painter.galley(
        egui::pos2(name_left, line_y - name.size().y / 2.0),
        name,
        colors.text,
    );

    let bar = egui::Rect::from_min_size(
        egui::pos2(content.left(), line_y + 12.0),
        egui::vec2(content.width(), BAR_HEIGHT),
    );
    style::usage_bar(painter, bar, fraction);

    let capacity = style::elided(
        painter,
        capacity,
        egui::FontId::proportional(CAPTION_SIZE),
        colors.secondary,
        content.width(),
    );
    painter.galley(
        egui::pos2(content.left(), bar.bottom() + 6.0),
        capacity,
        colors.secondary,
    );
}
