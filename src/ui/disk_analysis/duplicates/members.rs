//! Fixed-height rows share the result panel's cell painter and context menu.
use super::*;
use crate::app::disk_analysis_duplicates::DuplicateGroup;
use egui::{pos2, vec2, Rect, Sense};

pub(super) fn render(
    state: &mut DiskAnalysisState,
    ui: &mut egui::Ui,
    model: &DiskAnalysisModel,
    group: &DuplicateGroup,
    table: Rect,
    targets: Rect,
) {
    let colors = style::colors(ui.ctx());
    let heading = t!("disk_analysis.allocated_size");
    let size_width = ui
        .painter()
        .layout_no_wrap(
            heading.to_string(),
            egui::FontId::proportional(TABLE_FONT_SIZE),
            colors.secondary,
        )
        .size()
        .x;
    let inner = table.shrink2(vec2(6.0, 0.0));
    let allocated = (size_width + 16.0).max(112.0).min(inner.width() * 0.32);
    let name = (inner.width() * 0.24).clamp(116.0, 320.0);
    let path = inner.width() - name - allocated;
    let header = Rect::from_min_size(inner.min, vec2(inner.width(), HEADER_ROW_H));
    if ui.is_rect_visible(header) {
        ui.painter()
            .rect_filled(header.expand2(vec2(5.0, 0.0)), 0.0, colors.sidebar);
        style::hline(ui.painter(), table.x_range(), header.top(), ui.ctx());
        let mut x = header.left();
        for (label, width, right) in [
            (t!("disk_analysis.col_name"), name, false),
            (t!("disk_analysis.col_path"), path, false),
            (heading, allocated, true),
        ] {
            paint_cell(
                ui.painter(),
                header,
                &mut x,
                width,
                &label,
                right,
                colors.secondary,
            );
        }
    }
    let first = ((targets.top() - header.bottom()) / ROW_HEIGHT) as usize;
    let end = ((targets.bottom() - header.bottom()) / ROW_HEIGHT).ceil() as usize;
    for row in first..end.min(group.members.len()) {
        let idx = group.members[row].idx;
        let y = header.bottom() + row as f32 * ROW_HEIGHT;
        let rect = Rect::from_min_size(pos2(inner.left(), y), vec2(inner.width(), ROW_HEIGHT));
        let hit = rect.expand2(vec2(5.0, 0.0));
        let response = ui.interact(
            hit,
            ui.make_persistent_id(("duplicate_file", idx)),
            Sense::click(),
        );
        if !ui.is_rect_visible(hit) {
            reveal_focus(&response);
            continue;
        }
        let node = &model.nodes[idx as usize];
        let selected = state.selected == Some(idx);
        let fill =
            super::super::largest_items::row_background(ui, selected, response.hovered(), row);
        ui.painter().rect_filled(hit, 3.0, fill);
        style::hline(ui.painter(), hit.x_range(), y, ui.ctx());
        if response.has_focus() {
            settings_ui::paint_focus_outline(ui, hit, 3.0);
        }
        file_icon(
            ui.painter(),
            rect.left_center() + vec2(14.0, 0.0),
            style::ICON_SIZE,
            node,
        );
        let mut x = rect.left() + 22.0;
        let full_path = model.path_of(idx);
        let size = format_size(node.allocated_size);
        let name_cut = paint_cell(
            ui.painter(),
            rect,
            &mut x,
            name - 22.0,
            &node.name,
            false,
            colors.text,
        );
        let path_cut = paint_cell(
            ui.painter(),
            rect,
            &mut x,
            path,
            &full_path,
            false,
            colors.secondary,
        );
        let size_cut = paint_cell(
            ui.painter(),
            rect,
            &mut x,
            allocated,
            &size,
            true,
            colors.text,
        );
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                true,
                selected,
                &full_path,
            )
        });
        if let Some(pos) = response.hover_pos() {
            let offset = pos.x - rect.left();
            if offset < name && name_cut {
                response.clone().on_hover_text(&node.name);
            } else if (name..name + path).contains(&offset) && path_cut {
                response.clone().on_hover_text(full_path);
            } else if offset >= name + path && size_cut {
                response.clone().on_hover_text(size);
            }
        }
        if activated(&response) {
            if node.is_dir {
                state.navigate_to(idx);
            } else {
                state.reveal_file(idx);
            }
        }
        if !response.secondary_clicked() || pointer_inside(&response) {
            attach_row_menu(state, ui, &response, idx, true);
        }
    }
}
