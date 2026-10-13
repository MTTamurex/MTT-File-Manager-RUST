//! Cleanup review list: every category header plus every item of the
//! expanded categories, each with its own checkbox.
//!
//! All rows share one fixed height, so the list is virtualized with
//! `ScrollArea::show_rows` (only visible rows are built, even with thousands
//! of items). Rows are allocated at an exact size and hover only paints a
//! background, so nothing changes size on mouse-over and the card never
//! shifts.

use crate::app::cleanup_selection::{CategoryGroup, CategorySelection, CleanupSelection};
use crate::domain::cleanup::CleanupCategoryId;
use crate::infrastructure::windows::formatting::{format_date, format_size};
use eframe::egui::{self, RichText, Vec2};
use rust_i18n::t;
use rustc_hash::FxHashSet;

use crate::ui::components::cleanup_modal_frame::SCROLLBAR_GUTTER;
use crate::ui::theme;

const ROW_HEIGHT: f32 = 24.0;
const MAX_LIST_HEIGHT: f32 = 360.0;
/// Item rows are indented under their category header.
const ITEM_INDENT: f32 = 26.0;
const ROW_CORNER_RADIUS: f32 = 4.0;

/// What the user did in the list this frame (applied after rendering).
#[derive(Default)]
pub(crate) struct ListActions {
    pub toggle_expand: Option<CleanupCategoryId>,
    pub set_category: Option<(CleanupCategoryId, bool)>,
    pub set_item: Option<(usize, bool)>,
}

/// One list row: a category header (group index) or an item (candidate index).
#[derive(Debug, PartialEq, Eq)]
enum Row {
    Header(usize),
    Item(usize),
}

fn row_count(groups: &[CategoryGroup], expanded: &FxHashSet<CleanupCategoryId>) -> usize {
    groups
        .iter()
        .map(|group| {
            1 + if expanded.contains(&group.category) {
                group.item_count()
            } else {
                0
            }
        })
        .sum()
}

/// Maps a list row to its header or item (at most six groups: linear walk).
fn row_at(
    groups: &[CategoryGroup],
    expanded: &FxHashSet<CleanupCategoryId>,
    mut row: usize,
) -> Option<Row> {
    for (group_index, group) in groups.iter().enumerate() {
        if row == 0 {
            return Some(Row::Header(group_index));
        }
        row -= 1;
        if expanded.contains(&group.category) {
            if row < group.item_count() {
                return Some(Row::Item(group.range.start + row));
            }
            row -= group.item_count();
        }
    }
    None
}

pub(crate) fn category_label(category: CleanupCategoryId) -> String {
    match category {
        CleanupCategoryId::UserTemp => t!("cleanup.category.user_temp").to_string(),
        CleanupCategoryId::SystemTemp => t!("cleanup.category.system_temp").to_string(),
        CleanupCategoryId::DirectXShaderCache => {
            t!("cleanup.category.directx_shader_cache").to_string()
        }
        CleanupCategoryId::ErrorReports => t!("cleanup.category.error_reports").to_string(),
        CleanupCategoryId::CrashDumps => t!("cleanup.category.crash_dumps").to_string(),
        CleanupCategoryId::ExplorerThumbnailCache => {
            t!("cleanup.category.explorer_thumbnail_cache").to_string()
        }
    }
}

pub(crate) fn render_list(
    ui: &mut egui::Ui,
    selection: &CleanupSelection,
    expanded: &FxHashSet<CleanupCategoryId>,
    actions: &mut ListActions,
) {
    let groups = selection.groups();
    let total_rows = row_count(groups, expanded);
    ui.scope(|ui| {
        // No fade of a scrollbar computed from the previous (taller) list.
        ui.style_mut().animation_time = 0.0;
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .max_height(MAX_LIST_HEIGHT)
            .auto_shrink([false, true])
            .id_salt("cleanup_review_scroll")
            .show_rows(ui, ROW_HEIGHT, total_rows, |ui, range| {
                for row in range {
                    match row_at(groups, expanded, row) {
                        Some(Row::Header(group_index)) => render_header(
                            ui,
                            &groups[group_index],
                            expanded.contains(&groups[group_index].category),
                            actions,
                        ),
                        Some(Row::Item(index)) => render_item(ui, selection, index, actions),
                        None => {}
                    }
                }
            });
    });
}

/// Allocates one full-width row (minus the scrollbar gutter) and paints the
/// hover background. Returns the row rect and its click response.
fn allocate_row(ui: &mut egui::Ui) -> (egui::Rect, egui::Response) {
    let width = (ui.available_width() - SCROLLBAR_GUTTER).max(0.0);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, ROW_HEIGHT), egui::Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(
            rect,
            ROW_CORNER_RADIUS,
            ui.visuals().widgets.hovered.weak_bg_fill,
        );
    }
    (rect, response)
}

fn row_ui(ui: &mut egui::Ui, rect: egui::Rect) -> egui::Ui {
    ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    )
}

fn render_header(
    ui: &mut egui::Ui,
    group: &CategoryGroup,
    expanded: bool,
    actions: &mut ListActions,
) {
    let (rect, response) = allocate_row(ui);
    let state = group.selection();
    let mut row = row_ui(ui, rect);
    egui::Sides::new()
        .height(ROW_HEIGHT)
        .shrink_left()
        .truncate()
        .show(
            &mut row,
            |ui| {
                let mut checked = state == CategorySelection::All;
                let checkbox = egui::Checkbox::without_text(&mut checked)
                    .indeterminate(state == CategorySelection::Partial);
                if ui.add(checkbox).changed() {
                    // Partial or none → select all; all → clear.
                    actions.set_category = Some((group.category, state != CategorySelection::All));
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(category_label(group.category))
                            .size(14.0)
                            .strong()
                            .color(theme::text_color(ui.ctx())),
                    )
                    .selectable(false),
                );
            },
            |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "{}   {} / {} · {} / {}",
                            if expanded { "▾" } else { "▸" },
                            group.selected_count,
                            group.item_count(),
                            format_size(group.selected_bytes),
                            format_size(group.total_bytes),
                        ))
                        .size(12.5)
                        .color(theme::secondary_text_color(ui.ctx())),
                    )
                    .selectable(false),
                );
            },
        );
    if response.clicked() {
        actions.toggle_expand = Some(group.category);
    }
}

fn render_item(
    ui: &mut egui::Ui,
    selection: &CleanupSelection,
    index: usize,
    actions: &mut ListActions,
) {
    let Some(candidate) = selection.candidates().get(index) else {
        return;
    };
    let (rect, response) = allocate_row(ui);
    let selected = selection.is_selected(index);
    let mut item_rect = rect;
    item_rect.min.x += ITEM_INDENT;
    let mut row = row_ui(ui, item_rect);
    let name = candidate
        .path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| candidate.path.to_string_lossy().into_owned());
    egui::Sides::new()
        .height(ROW_HEIGHT)
        .shrink_left()
        .truncate()
        .show(
            &mut row,
            |ui| {
                let mut checked = selected;
                if ui.add(egui::Checkbox::without_text(&mut checked)).changed() {
                    actions.set_item = Some((index, checked));
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(name)
                            .size(12.5)
                            .color(theme::text_color(ui.ctx())),
                    )
                    .selectable(false),
                );
            },
            |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "{} · {}",
                            format_size(candidate.size),
                            format_date(candidate.modified_unix)
                        ))
                        .size(11.5)
                        .color(theme::secondary_text_color(ui.ctx())),
                    )
                    .selectable(false),
                );
            },
        );
    // Clicking anywhere else on the row toggles it too.
    let response = response.on_hover_text(candidate.path.to_string_lossy());
    if response.clicked() {
        actions.set_item = Some((index, !selected));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::cleanup::CleanupCandidate;
    use std::path::PathBuf;

    fn selection() -> CleanupSelection {
        let candidate = |path: &str, category, size| CleanupCandidate {
            path: PathBuf::from(path),
            category_id: category,
            size,
            is_dir: false,
            modified_unix: 0,
        };
        CleanupSelection::new(vec![
            candidate("a", CleanupCategoryId::UserTemp, 3),
            candidate("b", CleanupCategoryId::UserTemp, 2),
            candidate("c", CleanupCategoryId::CrashDumps, 1),
        ])
    }

    #[test]
    fn collapsed_list_has_only_headers() {
        let selection = selection();
        let expanded = FxHashSet::default();
        assert_eq!(row_count(selection.groups(), &expanded), 2);
        assert_eq!(
            row_at(selection.groups(), &expanded, 1),
            Some(Row::Header(1))
        );
        assert_eq!(row_at(selection.groups(), &expanded, 2), None);
    }

    #[test]
    fn expanded_category_lists_every_item_under_its_header() {
        let selection = selection();
        let mut expanded = FxHashSet::default();
        expanded.insert(CleanupCategoryId::UserTemp);
        let groups = selection.groups();
        assert_eq!(row_count(groups, &expanded), 4);
        let rows: Vec<_> = (0..4)
            .filter_map(|row| row_at(groups, &expanded, row))
            .collect();
        assert_eq!(
            rows,
            vec![Row::Header(0), Row::Item(0), Row::Item(1), Row::Header(1)]
        );
    }
}
