use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Ui};

use super::geometry::COLUMN_WIDTH;
use crate::domain::file_entry::FileEntry;
use crate::ui::views::list_view::item_renderer::prepare_list_item_resources;
use crate::ui::views::list_view::item_renderer_details::{render_item_icon, render_item_tooltip};
use crate::ui::views::list_view::{truncate_text_middle, ListViewContext, ListViewOperations};

#[allow(clippy::too_many_arguments)]
pub(super) fn render_visible_columns(
    ui: &mut Ui,
    viewport_rect: Rect,
    scroll_x: f32,
    rows_per_column: usize,
    ctx: &mut ListViewContext,
    ops: &mut dyn ListViewOperations,
    clicked_item: &mut Option<usize>,
    double_clicked_item: &mut Option<usize>,
    secondary_clicked_item: &mut Option<usize>,
    secondary_clicked_empty_area: &mut bool,
) {
    let row_height = super::geometry::row_height(ui);
    let column_count = ctx.items.len().div_ceil(rows_per_column);
    let first_column = ((scroll_x / COLUMN_WIDTH).floor() as usize).saturating_sub(1);
    let last_column =
        (((scroll_x + viewport_rect.width()) / COLUMN_WIDTH).ceil() as usize + 1).min(column_count);
    let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(viewport_rect));
    child_ui.set_clip_rect(viewport_rect.intersect(ui.clip_rect()));
    let clip = child_ui.clip_rect();
    *ctx.visible_index_range = super::geometry::visible_item_range(
        scroll_x + (clip.left() - viewport_rect.left()),
        if clip.is_positive() {
            clip.width()
        } else {
            0.0
        },
        rows_per_column,
        ctx.items.len(),
    );

    for column in first_column..last_column {
        for row in 0..rows_per_column {
            let index = column * rows_per_column + row;
            if index >= ctx.items.len() {
                break;
            }
            let rect = Rect::from_min_size(
                egui::pos2(
                    viewport_rect.left() + column as f32 * COLUMN_WIDTH - scroll_x,
                    viewport_rect.top() + row as f32 * row_height,
                ),
                egui::vec2(COLUMN_WIDTH, row_height),
            );
            render_column_item(
                &mut child_ui,
                index,
                row,
                rect,
                ctx,
                ops,
                clicked_item,
                double_clicked_item,
                secondary_clicked_item,
                secondary_clicked_empty_area,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_grouped_columns(
    ui: &mut Ui,
    viewport_rect: Rect,
    item_top: f32,
    scroll_x: f32,
    rows_per_column: usize,
    ctx: &mut ListViewContext,
    ops: &mut dyn ListViewOperations,
    clicked_item: &mut Option<usize>,
    double_clicked_item: &mut Option<usize>,
    secondary_clicked_item: &mut Option<usize>,
    secondary_clicked_empty_area: &mut bool,
) {
    let row_height = super::geometry::row_height(ui);
    *ctx.visible_index_range = None;
    let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(viewport_rect));
    child_ui.set_clip_rect(viewport_rect.intersect(ui.clip_rect()));
    let first_visible_column = ((scroll_x / COLUMN_WIDTH).floor() as usize).saturating_sub(1);
    let last_visible_column =
        ((scroll_x + viewport_rect.width()) / COLUMN_WIDTH).ceil() as usize + 1;
    let mut group_start_column = 0usize;
    let mut visible_min = usize::MAX;
    let mut visible_max = 0usize;

    for section in &ctx.group_projection.sections {
        if group_start_column >= last_visible_column {
            break;
        }
        if ctx.collapsed_groups.contains(&section.key) {
            group_start_column += 1;
            continue;
        }
        let indices = &section.item_indices;
        let group_columns = indices.len().div_ceil(rows_per_column).max(1);
        let visible_start = first_visible_column.max(group_start_column);
        let visible_end = last_visible_column.min(group_start_column + group_columns);
        for column in visible_start..visible_end {
            let local_column = column - group_start_column;
            let first_position = local_column * rows_per_column;
            let last_position = (first_position + rows_per_column).min(indices.len());
            for (row, &item_index) in indices[first_position..last_position].iter().enumerate() {
                if item_index >= ctx.items.len() {
                    continue;
                }
                let rect = Rect::from_min_size(
                    egui::pos2(
                        viewport_rect.left() + column as f32 * COLUMN_WIDTH - scroll_x,
                        item_top + row as f32 * row_height,
                    ),
                    egui::vec2(COLUMN_WIDTH, row_height),
                );
                if child_ui.is_visible() && rect.intersect(child_ui.clip_rect()).is_positive() {
                    visible_min = visible_min.min(item_index);
                    visible_max = visible_max.max(item_index);
                    ctx.visible_group_paths
                        .push((item_index, ctx.items[item_index].path.clone()));
                }
                render_column_item(
                    &mut child_ui,
                    item_index,
                    row,
                    rect,
                    ctx,
                    ops,
                    clicked_item,
                    double_clicked_item,
                    secondary_clicked_item,
                    secondary_clicked_empty_area,
                );
            }
        }
        group_start_column += group_columns;
    }
    *ctx.visible_index_range = (visible_min != usize::MAX).then_some((visible_min, visible_max));
}

#[allow(clippy::too_many_arguments)]
fn render_column_item(
    ui: &mut Ui,
    index: usize,
    stripe_row: usize,
    rect: Rect,
    ctx: &mut ListViewContext,
    ops: &mut dyn ListViewOperations,
    clicked_item: &mut Option<usize>,
    double_clicked_item: &mut Option<usize>,
    secondary_clicked_item: &mut Option<usize>,
    secondary_clicked_empty_area: &mut bool,
) {
    let item = &ctx.items[index];
    let visible = ui.is_visible() && rect.intersect(ui.clip_rect()).is_positive();
    let prepare = visible
        || ctx.last_scroll_time.elapsed() >= crate::app::state::THUMBNAIL_SCROLL_SETTLING_DURATION;
    if prepare {
        prepare_list_item_resources(ui, index, item, visible, ctx, ops);
    }

    ui.push_id(("column_item", index), |ui| {
        let response = ui.interact(rect, ui.id().with(index), Sense::click_and_drag());
        crate::ui::new_tab_request::item_middle_click(&response, item, ctx.is_recycle_bin_view);
        if response.clicked() {
            *clicked_item = Some(index);
        }
        if response.double_clicked() {
            *double_clicked_item = Some(index);
        }
        let is_selected = crate::ui::views::common::effective_item_selection(
            ctx.multi_selection.contains(&item.path),
            ctx.rectangle_selection_state
                .map(|state| state.preview_contains(index)),
        );
        let has_tag = crate::domain::file_tag::tag_ids_for_path(ctx.tag_assignments, &item.path)
            .is_some_and(|ids| ids.iter().any(|id| ctx.tag_definitions.contains_key(id)));
        let tag_offset = if has_tag { 12.0 } else { 0.0 };
        let rename_name_rect = Rect::from_min_size(
            rect.min + egui::vec2(24.0 + tag_offset, 2.0),
            egui::vec2(
                (COLUMN_WIDTH - 32.0 - tag_offset).max(0.0),
                rect.height() - 4.0,
            ),
        );
        if !ctx.compact
            && !ctx.is_recycle_bin_view
            && !ctx.global_search_active
            && ctx.renaming_state.is_none()
            && (ctx.selected_item == Some(index) || response.clicked() || response.double_clicked())
            && crate::ui::components::inline_rename::selected_name_click_starts_rename(
                ui,
                ctx.rename_click_scope,
                &response,
                &item.path,
                rename_name_rect,
                ctx.selected_item == Some(index) && ctx.multi_selection.len() <= 1,
            )
        {
            ctx.rename_requested_item = Some(index);
        }
        if response.secondary_clicked() {
            let content_hit = ui
                .input(|input| input.pointer.interact_pos())
                .is_some_and(|point| {
                    column_item_content_contains_pointer(ui, item, rect, ctx, point)
                });
            if ctx.is_computer_view
                || crate::ui::views::common::secondary_click_targets_item(is_selected, content_hit)
            {
                *secondary_clicked_item = Some(index);
            } else {
                *secondary_clicked_empty_area = true;
            }
        }

        let (press_origin, pointer_pos, primary_button_down) = ui.input(|input| {
            (
                input.pointer.press_origin(),
                input.pointer.hover_pos(),
                input.pointer.button_down(egui::PointerButton::Primary),
            )
        });
        let drag_candidate = crate::ui::views::common::should_start_item_drag(
            response.drag_started_by(egui::PointerButton::Primary),
            response.dragged_by(egui::PointerButton::Primary),
            primary_button_down,
            response.is_pointer_button_down_on() && primary_button_down,
            press_origin,
            pointer_pos,
        );
        if drag_candidate && ctx.rectangle_selection_state.is_none() {
            if ctx.is_computer_view {
                *ctx.drag_started_item = Some(index);
            } else if let Some(origin) = ui.input(|input| input.pointer.press_origin()) {
                if column_item_content_contains_pointer(ui, item, rect, ctx, origin) {
                    *ctx.drag_started_item = Some(index);
                } else {
                    ctx.rectangle_selection_frame.request_start(origin);
                }
            }
        }
        if !prepare
            && ctx
                .renaming_state
                .as_ref()
                .is_none_or(|(path, _)| *path != item.path)
        {
            return;
        }
        let pointer_over_drop_candidate = ctx.is_item_dragging
            && item.is_dir
            && ctx
                .external_drop_pointer_pos
                .map(|position| rect.contains(position))
                .unwrap_or_else(|| response.contains_pointer());
        if pointer_over_drop_candidate {
            *ctx.drag_hovered_item = Some(index);
        }

        let allow_hover = matches!(ctx.last_input, crate::app::state::LastInput::Mouse);
        let is_hovered = allow_hover && response.hovered() && !is_selected;
        let is_focused = ctx.selected_item == Some(index);
        let accent = crate::ui::theme::accent_color(ui.ctx());
        let visual_rect = rect.shrink2(egui::vec2(2.0, 0.0));

        crate::ui::list_stripes::paint(ui, visual_rect, stripe_row);

        if is_selected {
            ui.painter().rect_stroke(
                visual_rect,
                4.0,
                egui::Stroke::new(2.0, accent),
                egui::StrokeKind::Inside,
            );
        } else if is_hovered || is_focused {
            ui.painter().rect_stroke(
                visual_rect,
                4.0,
                egui::Stroke::new(1.0, accent.gamma_multiply(0.35)),
                egui::StrokeKind::Inside,
            );
        }

        if pointer_over_drop_candidate {
            ui.painter().rect_stroke(
                visual_rect.shrink(1.0),
                4.0,
                egui::Stroke::new(2.0, accent),
                egui::StrokeKind::Inside,
            );
        }

        crate::ui::clipboard_feedback::paint(ui, visual_rect, &item.path);
        let opacity = if item.is_hidden { 0.5 } else { 1.0 };
        let icon = render_item_icon(
            ui,
            item,
            ctx,
            ops,
            rect,
            Color32::WHITE.gamma_multiply(
                opacity * crate::ui::clipboard_feedback::icon_opacity(ui.ctx(), &item.path),
            ),
        );
        // Tooltip layer: drawn after the icon so the card reuses it.
        if !ctx.is_item_dragging && ctx.rectangle_selection_state.is_none() {
            render_item_tooltip(
                ui,
                &response,
                item,
                ctx,
                ctx.is_recycle_bin_view,
                icon.as_ref(),
            );
        }
        render_column_item_name(ui, index, item, rect, is_selected, opacity, ctx, ops);
    });
}

fn column_item_content_contains_pointer(
    ui: &Ui,
    item: &FileEntry,
    rect: Rect,
    ctx: &ListViewContext,
    point: Pos2,
) -> bool {
    let icon_rect = Rect::from_min_size(rect.min + egui::vec2(4.0, 4.0), egui::vec2(16.0, 16.0));
    if icon_rect.expand(2.0).contains(point) {
        return true;
    }

    let has_tag = crate::domain::file_tag::tag_ids_for_path(ctx.tag_assignments, &item.path)
        .is_some_and(|ids| ids.iter().any(|id| ctx.tag_definitions.contains_key(id)));
    let tag_offset = if has_tag { 12.0 } else { 0.0 };
    if has_tag
        && Rect::from_center_size(
            Pos2::new(rect.left() + 27.0, rect.center().y),
            egui::vec2(9.0, 9.0),
        )
        .expand(2.0)
        .contains(point)
    {
        return true;
    }
    let max_width = COLUMN_WIDTH - 32.0 - tag_offset;
    let font = FontId::proportional(12.0);
    let name = crate::ui::components::item_slot::display_name_for_item(item);
    let display_name = truncate_text_middle(name.as_ref(), max_width, &font, ui);
    let text_width = ui
        .painter()
        .layout_no_wrap(display_name, font, Color32::WHITE)
        .rect
        .width();
    Rect::from_min_size(
        rect.min + egui::vec2(24.0 + tag_offset, 3.0),
        egui::vec2(text_width.min(max_width), rect.height() - 6.0),
    )
    .expand(3.0)
    .contains(point)
}

#[allow(clippy::too_many_arguments)]
fn render_column_item_name(
    ui: &mut Ui,
    index: usize,
    item: &FileEntry,
    rect: Rect,
    is_selected: bool,
    opacity: f32,
    ctx: &mut ListViewContext,
    ops: &mut dyn ListViewOperations,
) {
    let tag_color = crate::domain::file_tag::tag_ids_for_path(ctx.tag_assignments, &item.path)
        .and_then(|ids| ids.iter().find_map(|id| ctx.tag_definitions.get(id)))
        .map(|tag| tag.color.to_color32());
    let tag_offset = if tag_color.is_some() { 12.0 } else { 0.0 };
    if let Some(color) = tag_color {
        crate::ui::tag_icon::paint_filled(
            ui.painter(),
            Pos2::new(rect.left() + 27.0, rect.center().y),
            9.0,
            color.gamma_multiply(opacity),
        );
    }

    if ctx
        .renaming_state
        .as_ref()
        .is_some_and(|(path, _)| *path == item.path)
    {
        let mut text = ctx
            .renaming_state
            .as_ref()
            .map(|(_, text)| text.clone())
            .unwrap_or_default();
        let edit_rect = Rect::from_min_size(
            rect.min + egui::vec2(24.0 + tag_offset, 2.0),
            egui::vec2(COLUMN_WIDTH - 32.0 - tag_offset, rect.height() - 4.0),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(edit_rect), |ui| {
            let response = ui.add(
                egui::TextEdit::singleline(&mut text)
                    .id_source(("rename_input_column_list", &item.path)),
            );
            let text_menu_active = crate::ui::components::inline_rename::add_text_context_menu(
                ui,
                &response,
                &mut text,
                ctx.focus_rename,
            );
            if ctx.focus_rename {
                response.request_focus();
                let mut state =
                    egui::widgets::text_edit::TextEditState::load(ui.ctx(), response.id)
                        .unwrap_or_default();
                let char_count = text.chars().count();
                let select_end = if item.is_dir {
                    char_count
                } else {
                    text.rfind('.')
                        .map(|byte_pos| text[..byte_pos].chars().count())
                        .filter(|&position| position > 0)
                        .unwrap_or(char_count)
                };
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(select_end),
                    )));
                state.store(ui.ctx(), response.id);
            }
            let commit = (response.has_focus()
                && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                || (response.lost_focus() && !text_menu_active.menu_active);
            if commit {
                ops.rename_with_shell(index);
            }
        });
        if let Some((_, rename_text)) = ctx.renaming_state.as_mut() {
            *rename_text = text;
        }
        return;
    }

    let font = FontId::proportional(12.0);
    let name = crate::ui::components::item_slot::display_name_for_item(item);
    let display_name =
        truncate_text_middle(name.as_ref(), COLUMN_WIDTH - 32.0 - tag_offset, &font, ui);
    let color = if is_selected {
        crate::ui::theme::selection_text_color(ui.ctx())
    } else {
        crate::ui::file_type_colors::name_color(
            ui.ctx(),
            item,
            crate::ui::theme::text_color(ui.ctx()),
        )
    }
    .gamma_multiply(opacity);
    ui.painter().text(
        rect.min + egui::vec2(24.0 + tag_offset, 5.0),
        egui::Align2::LEFT_TOP,
        display_name,
        font,
        color,
    );
}
