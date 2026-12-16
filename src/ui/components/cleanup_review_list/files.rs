//! Fixed table chrome and a virtualized viewport into the active category.

use super::{
    group_checkbox, scroll_area, CategoryGroup, CleanupState, ListActions, SCROLLBAR_GUTTER,
};
use crate::infrastructure::windows::formatting::{format_date, format_size};
use crate::ui::components::{
    cleanup_modal_review::selected_items, copy_progress_panel::presentation, settings_ui,
};
use crate::ui::fonts::layout::row_height;
use crate::ui::theme;
use eframe::egui::{self, vec2, Align, Layout, Rect, RichText, Sense, Ui, UiBuilder};
use rust_i18n::t;

pub(super) fn show(
    ui: &mut Ui,
    state: &CleanupState,
    group: &CategoryGroup,
    actions: &mut ListActions,
) {
    let colors = theme::settings_colors(ui.ctx());
    let height = row_height(ui, 28.0, 12.5, 6.0);
    let compact = ui.available_height() < 220.0;
    let summary = format!(
        "{} · {}",
        selected_items(group.selected_count),
        format_size(group.selected_bytes)
    );
    let (summary_row, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), if compact { 26.0 } else { 36.0 }),
        Sense::hover(),
    );
    cell(
        ui,
        summary_row.shrink2(vec2(12.0, 0.0)),
        RichText::new(summary).size(12.5).color(colors.secondary),
        false,
    );

    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter().rect_filled(head, 0, colors.card);
    let date_width = row_height(ui, 0.0, 12.0, 0.0) * 6.5;
    let columns = Columns::new(head, date_width);
    group_checkbox(ui, columns.check, group, actions);
    let title = |text| {
        RichText::new(text)
            .size(12.0)
            .strong()
            .color(colors.secondary)
    };
    cell(ui, columns.name, title(t!("list_view.name")), false);
    cell(ui, columns.size, title(t!("list_view.size_col")), true);
    cell(
        ui,
        columns.modified,
        title(t!("export_listing.modified")),
        true,
    );

    let mut viewport = ui.available_rect_before_wrap();
    if group.item_count() == 0 {
        let message = if state.selection.is_empty() {
            t!("cleanup.no_candidates")
        } else {
            t!("cleanup.empty_category")
        };
        ui.place(
            viewport.shrink(6.0),
            egui::Label::new(RichText::new(message).size(13.0).color(colors.secondary)).wrap(),
        );
        return;
    }
    if !compact && group.item_count() as f32 * height > viewport.height() {
        let (body, footer) = viewport.split_top_bottom_at_y(viewport.bottom() - 30.0);
        viewport = body;
        ui.painter()
            .hline(footer.x_range(), footer.top(), (1.0, colors.card_border));
        let total = t!("cleanup.category_total", count = group.item_count());
        cell(
            ui,
            footer.shrink2(vec2(12.0, 0.0)),
            RichText::new(total).size(12.0).color(colors.secondary),
            false,
        );
    }
    let mut list = ui.new_child(UiBuilder::new().max_rect(viewport).id_salt(group.category));
    list.shrink_clip_rect(viewport);
    scroll_area(("files", state.current_scan_generation(), group.category)).show_rows(
        &mut list,
        height,
        group.item_count(),
        |ui, visible| {
            if !ui.is_visible() {
                return;
            }
            let clip = ui.clip_rect();
            let pixel = 1.0 / ui.pixels_per_point();
            for row in visible {
                let index = group.range.start + row;
                let (_, rect) = ui.allocate_space(vec2(ui.available_width(), height));
                // show_rows also supplies a buffer row. A row touching the
                // bottom edge must not take Tab and scroll in another buffer row.
                if rect.intersect(clip).height() < pixel {
                    continue;
                }
                // show_rows skips one auto-id per hidden row, while a row here
                // allocates several widgets. Keep focus tied to the candidate.
                let mut item =
                    ui.new_child(UiBuilder::new().max_rect(rect).id(ui.id().with(index)));
                file_row(&mut item, state, index, date_width, actions);
            }
        },
    );
}

/// Derive header and body cells from the same edges, including space for
/// the floating scrollbar. The name gets the remaining width.
struct Columns {
    check: Rect,
    name: Rect,
    size: Rect,
    modified: Rect,
}

impl Columns {
    fn new(row: Rect, date_width: f32) -> Self {
        let row = row
            .with_min_x(row.left() + 10.0)
            .with_max_x(row.right() - SCROLLBAR_GUTTER - 4.0);
        let (check, text) = row.split_left_right_at_x(row.left() + 24.0);
        let (rest, modified) = text
            .split_left_right_at_x(text.right() - (text.width() * 0.42).min(date_width.max(128.0)));
        let (name, size) =
            rest.split_left_right_at_x(rest.right() - (text.width() * 0.25).min(94.0));
        Self {
            check,
            name,
            size: size.with_min_x(size.left() + 6.0),
            modified: modified.with_min_x(modified.left() + 8.0),
        }
    }
}

fn cell(ui: &mut Ui, rect: Rect, text: RichText, right: bool) {
    let layout = if right {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };
    let mut cell = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    cell.add(egui::Label::new(text).selectable(false).truncate());
}

fn file_row(
    ui: &mut Ui,
    state: &CleanupState,
    index: usize,
    date_width: f32,
    actions: &mut ListActions,
) {
    let selection = &state.selection;
    let candidate = &selection.candidates()[index];
    let rect = ui.max_rect();
    let colors = theme::settings_colors(ui.ctx());
    let columns = Columns::new(rect, date_width);
    // The checkbox owns the whole row: mouse and keyboard share a single target.
    let target = rect
        .with_min_x(columns.check.left())
        .with_max_x(rect.right() - SCROLLBAR_GUTTER);
    if ui.rect_contains_pointer(target) {
        ui.painter()
            .rect_filled(rect, 0, settings_ui::hover_fill(ui.ctx()));
    }
    ui.painter()
        .hline(rect.x_range(), rect.bottom(), (1.0, colors.separator));
    let selected = selection.is_selected(index);
    let mut checked = selected;
    let mut check = ui.new_child(
        UiBuilder::new()
            .max_rect(target)
            .layout(Layout::top_down_justified(Align::Min)),
    );
    check.spacing_mut().interact_size.y = target.height();
    crate::ui::components::cleanup_modal_frame::checkbox_style(&mut check, selected);
    let response = check.add(egui::Checkbox::without_text(&mut checked));
    if response.has_focus() {
        settings_ui::paint_focus_outline(ui, rect, 3.0);
    }
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if response.changed() {
        actions.set_item = Some((index, checked));
    }
    let name = candidate
        .path
        .file_name()
        .unwrap_or(candidate.path.as_os_str())
        .to_string_lossy();
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label(name.as_ref()));
    response.on_hover_ui(|ui| {
        ui.label(candidate.path.to_string_lossy());
    });
    let mut name_cell = ui.new_child(
        UiBuilder::new()
            .max_rect(columns.name)
            .layout(Layout::left_to_right(Align::Center)),
    );
    name_cell.add(
        presentation::filename_label(RichText::new(name).size(12.5).color(colors.text))
            .selectable(false),
    );
    cell(
        ui,
        columns.size,
        RichText::new(format_size(candidate.size))
            .size(12.0)
            .color(colors.text),
        true,
    );
    cell(
        ui,
        columns.modified,
        RichText::new(format_date(candidate.modified_unix))
            .size(12.0)
            .color(colors.secondary),
        true,
    );
}
