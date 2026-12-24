//! Fixed table chrome and a virtualized viewport into the active category.

use super::{
    category_description, clicked_inside, group_checkbox, scroll_area, CategoryGroup,
    CleanupColumn, CleanupState, ListActions, SCROLLBAR_GUTTER,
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
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(12, if compact { 4 } else { 8 }))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(category_description(group.category))
                        .size(12.5)
                        .color(colors.secondary),
                )
                .wrap(),
            );
            // In short panes the same totals are already on the category row.
            if !compact {
                ui.add_space(4.0);
                let summary = format!(
                    "{} · {}",
                    selected_items(group.selected_count),
                    format_size(group.selected_bytes)
                );
                ui.add(
                    egui::Label::new(RichText::new(summary).size(12.5).color(colors.text))
                        .truncate(),
                );
            }
        });

    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter().rect_filled(head, 0, colors.card);
    let date_width = row_height(ui, 0.0, 12.0, 0.0) * 6.5;
    let columns = Columns::new(head, date_width);
    group_checkbox(ui, columns.check, group, actions);
    for (column, rect, label) in [
        (CleanupColumn::Name, columns.name, t!("list_view.name")),
        (CleanupColumn::Size, columns.size, t!("list_view.size_col")),
        (
            CleanupColumn::Modified,
            columns.modified,
            t!("export_listing.modified"),
        ),
    ] {
        if sort_header(ui, group, column, rect, &label) {
            actions.sort = Some((group.category, column));
        }
    }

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
    let mut scroll = scroll_area(("files", state.current_scan_generation(), group.category));
    if actions.sort.is_some() {
        scroll = scroll.vertical_scroll_offset(0.0);
    }
    scroll.show_rows(&mut list, height, group.item_count(), |ui, visible| {
        if !ui.is_visible() {
            return;
        }
        let clip = ui.clip_rect();
        let pixel = 1.0 / ui.pixels_per_point();
        for row in visible {
            let index = state.selection.candidate_index(group.range.start + row);
            let (_, rect) = ui.allocate_space(vec2(ui.available_width(), height));
            // show_rows also supplies a buffer row. A row touching the
            // bottom edge must not take Tab and scroll in another buffer row.
            if rect.intersect(clip).height() < pixel {
                continue;
            }
            // show_rows skips one auto-id per hidden row, while a row here
            // allocates several widgets. Keep focus tied to the candidate.
            let mut item = ui.new_child(UiBuilder::new().max_rect(rect).id(ui.id().with(index)));
            file_row(&mut item, state, index, date_width, actions);
        }
    });
}

fn sort_header(
    ui: &mut Ui,
    group: &CategoryGroup,
    column: CleanupColumn,
    rect: Rect,
    label: &str,
) -> bool {
    let colors = theme::settings_colors(ui.ctx());
    let right = column != CleanupColumn::Name;
    let title = RichText::new(label).size(12.0).strong();
    if group.item_count() < 2 {
        cell(ui, rect, title.color(colors.secondary), right);
        return false;
    }
    let response = ui
        .interact(rect, ui.id().with((group.category, column)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let direction = if group.sort.next(column).descending {
        t!("search.sort_descending")
    } else {
        t!("search.sort_ascending")
    };
    let hint = format!("{} {label} · {direction}", t!("export_listing.sort_by"));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &hint));
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, 3, settings_ui::hover_fill(ui.ctx()));
    }
    if response.has_focus() {
        settings_ui::paint_focus_outline(ui, rect.shrink(1.0), 3.0);
    }
    let active = group.sort.column == column;
    let color = if active {
        colors.text
    } else {
        colors.secondary
    };
    let arrow = if active { 13.0 } else { 0.0 };
    let galley = egui::WidgetText::from(title.color(color)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (rect.width() - arrow).max(1.0),
        egui::TextStyle::Button,
    );
    let x = if right {
        rect.right() - galley.size().x - arrow
    } else {
        rect.left()
    };
    let y = rect.center().y;
    if active {
        ui.ctx().accesskit_node_builder(response.id, |node| {
            use egui::accesskit::SortDirection;
            node.set_sort_direction(if group.sort.descending {
                SortDirection::Descending
            } else {
                SortDirection::Ascending
            });
        });
        let center = egui::pos2(x + galley.size().x + 8.0, y);
        let dy = if group.sort.descending { 2.0 } else { -2.0 };
        ui.painter().add(egui::Shape::line(
            vec![
                center - vec2(4.0, dy),
                center + vec2(0.0, dy),
                center + vec2(4.0, -dy),
            ],
            egui::Stroke::new(1.5, colors.accent),
        ));
    }
    ui.painter()
        .galley(egui::pos2(x, y - galley.size().y * 0.5), galley, color);
    clicked_inside(&response.on_hover_text(hint))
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
    // The same candidate can move during a press, e.g. via keyboard sorting.
    if clicked_inside(&response) {
        actions.set_item = Some((index, checked));
    }
    let name = candidate.file_name();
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
