//! One search result: icon, name (with the matched part highlighted), type
//! and folder, tag mark, and the Open / Show in folder actions, which appear
//! on the selected or hovered row.

use crate::app::global_search_state::{GlobalSearchInteractionTarget, RowOrder};
use crate::app::state::ImageViewerApp;
use crate::domain::file_entry::IconSize;
use crate::ui::components::settings_ui::{self, SettingsIcon};
use crate::ui::theme;
use crate::workers::global_search_worker::SearchSource;
use eframe::egui;
use mtt_search_protocol::search_pattern::SearchMode;

use super::actions::{self, ResultAction};

const COMFORTABLE_HEIGHT: f32 = 46.0;
const COMPACT_HEIGHT: f32 = 30.0;
const ACTION_SIZE: f32 = 24.0;
const ACTION_GAP: f32 = 2.0;
const PADDING_X: f32 = 10.0;

mod interactions;
mod name_text;
mod rename;
mod tooltip;

pub(super) fn row_height(compact: bool) -> f32 {
    if compact {
        COMPACT_HEIGHT
    } else {
        COMFORTABLE_HEIGHT
    }
}

/// Localized action names, looked up once per frame for every row.
pub(super) struct RowLabels {
    pub(super) open: String,
    pub(super) show_in_folder: String,
}

#[inline]
fn cache_key_for_icon(path: &std::path::Path, size: IconSize) -> String {
    format!("{}_{:?}", path.to_string_lossy(), size)
}

#[inline]
fn lookup_icon_with_size_guard(
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    path: &std::path::Path,
    is_dir: bool,
) -> Option<egui::TextureHandle> {
    if let Some(icon) =
        app.item_icon_loader
            .get_or_load_icon_sized(ctx, path, IconSize::Large, is_dir, false)
    {
        return Some(icon);
    }

    let small_key = cache_key_for_icon(path, IconSize::Small);
    app.item_icon_loader.icon_cache.get(&small_key).cloned()
}

#[inline]
fn lookup_cached_icon_only(
    app: &mut ImageViewerApp,
    path: &std::path::Path,
    is_dir: bool,
) -> Option<egui::TextureHandle> {
    if !is_dir {
        if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
            let ext_key = format!(
                "{}_{:?}",
                crate::infrastructure::windows::icons::canonical_icon_ext(
                    &ext.to_ascii_lowercase()
                ),
                IconSize::Large
            );
            if let Some(icon) = app.item_icon_loader.extension_cache.get(&ext_key) {
                return Some(icon.clone());
            }

            let small_ext_key = format!(
                "{}_{:?}",
                crate::infrastructure::windows::icons::canonical_icon_ext(
                    &ext.to_ascii_lowercase()
                ),
                IconSize::Small
            );
            if let Some(icon) = app.item_icon_loader.extension_cache.get(&small_ext_key) {
                return Some(icon.clone());
            }
        }
    }

    let large_key = cache_key_for_icon(path, IconSize::Large);
    if let Some(icon) = app.item_icon_loader.icon_cache.get(&large_key) {
        return Some(icon.clone());
    }

    let small_key = cache_key_for_icon(path, IconSize::Small);
    app.item_icon_loader.icon_cache.get(&small_key).cloned()
}

fn request_icon(
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    path: &std::path::Path,
    is_dir: bool,
    has_priority: bool,
    icon_request_budget: &mut usize,
) -> Option<egui::TextureHandle> {
    let may_spend_budget = *icon_request_budget > 0;
    let texture = if has_priority || may_spend_budget {
        lookup_icon_with_size_guard(app, ctx, path, is_dir)
    } else {
        lookup_cached_icon_only(app, path, is_dir)
    };
    if texture.is_none()
        && !is_dir
        && (has_priority || may_spend_budget)
        && !app.loading_icons.contains(path, IconSize::Large)
        && !app.failed_icons.contains(path, IconSize::Large)
    {
        match app.request_icon_load(path.to_path_buf(), IconSize::Large) {
            crate::app::state::IconRequestOutcome::Enqueued
                if !has_priority && may_spend_budget =>
            {
                *icon_request_budget = icon_request_budget.saturating_sub(1);
            }
            crate::app::state::IconRequestOutcome::Backpressured => *icon_request_budget = 0,
            _ => {}
        }
    }
    texture
}

/// A square icon button drawn on the row; only rows that show actions call it.
fn action_button(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id: egui::Id,
    icon: SettingsIcon,
    label: &str,
    on_selection: bool,
) -> egui::Response {
    let response = ui
        .interact(rect, id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label);
    let colors = theme::settings_colors(ui.ctx());
    let active = response.hovered() || response.has_focus();
    if active {
        ui.painter().rect_filled(rect, 5.0, colors.control_hover);
    }
    let color = if active {
        colors.accent
    } else if on_selection {
        theme::selection_text_color(ui.ctx())
    } else {
        colors.secondary
    };
    settings_ui::paint_icon(ui.painter(), icon, rect.center(), 15.0, color);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    response
}

/// Highlights reproduce the engine's own matching. Everything's regex
/// engine differs from PCRE2, and a virtual Everything list uses Everything's
/// own syntax, which only matches like MTT for plain words.
fn highlight_allowed(app: &ImageViewerApp) -> bool {
    let search = &app.global_search;
    if search.everything_view.is_active() {
        return super::everything_list::plain_words(search);
    }
    !(search.search_mode == SearchMode::Regex
        && search.result_source == Some(SearchSource::Everything))
}

/// A quiet bar where the name of a row being read will appear.
fn paint_placeholder(ui: &egui::Ui, row_rect: egui::Rect, compact: bool) {
    let colors = theme::settings_colors(ui.ctx());
    let content = row_rect.shrink2(egui::vec2(PADDING_X, 0.0));
    let height = if compact { 8.0 } else { 10.0 };
    let bar = egui::Rect::from_min_size(
        egui::pos2(content.left(), content.center().y - height / 2.0),
        egui::vec2((content.width() * 0.45).max(40.0), height),
    );
    ui.painter()
        .rect_filled(bar, height / 2.0, colors.separator);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_result_row(
    ui: &mut egui::Ui,
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    source_idx: usize,
    ordered_indices: &RowOrder,
    row_rect: egui::Rect,
    hover_color: egui::Color32,
    icon_request_budget: &mut usize,
    labels: &RowLabels,
    activate_result: &mut Option<ResultAction>,
) {
    let Some((full_path, result_name, is_dir, size)) =
        app.global_search.result(source_idx).map(|result| {
            (
                result.full_path.clone(),
                result.name.clone(),
                result.is_dir,
                result.size,
            )
        })
    else {
        // A virtual row whose page is still being read.
        if app.global_search.everything_view.is_active() {
            paint_placeholder(ui, row_rect, app.global_search.view.compact_rows);
        }
        return;
    };
    let compact = app.global_search.view.compact_rows;
    let colors = theme::settings_colors(ui.ctx());

    let row_resp = ui.interact(
        row_rect,
        ui.id().with(("global_search_row", source_idx)),
        egui::Sense::click_and_drag(),
    );
    if ui.is_enabled() {
        interactions::handle_selection_and_context_menu(
            app,
            ctx,
            &row_resp,
            source_idx,
            ordered_indices,
            row_rect,
            &full_path,
            is_dir,
        );
    }

    let is_selected = app.global_search.selected_indices.contains(&source_idx);
    let is_renaming = app
        .global_search
        .rename_state
        .as_ref()
        .is_some_and(|rename| rename.source_index == source_idx);
    let content = row_rect.shrink2(egui::vec2(PADDING_X, 0.0));
    // Actions keep their space on every row so names never shift on hover.
    let folder_rect = egui::Rect::from_center_size(
        egui::pos2(content.right() - ACTION_SIZE / 2.0, content.center().y),
        egui::Vec2::splat(ACTION_SIZE),
    );
    let open_rect = folder_rect.translate(egui::vec2(-(ACTION_SIZE + ACTION_GAP), 0.0));
    let actions_rect = open_rect.union(folder_rect);
    // The action buttons sit on top of the row and take its hover; the row
    // still counts as hovered while the pointer is on them.
    let pointer_on_actions = ui
        .ctx()
        .pointer_hover_pos()
        .is_some_and(|pos| actions_rect.contains(pos) && ui.clip_rect().contains(pos))
        && ui.ui_contains_pointer();
    let row_hovered = row_resp.hovered() || pointer_on_actions;

    let surface = row_rect.shrink2(egui::vec2(4.0, 1.0));
    if is_selected {
        ui.painter()
            .rect_filled(surface, 5.0, theme::selection_color(ui.ctx()));
    } else if row_hovered {
        ui.painter().rect_filled(surface, 5.0, hover_color);
    } else {
        ui.painter().hline(
            surface.shrink2(egui::vec2(6.0, 0.0)).x_range(),
            row_rect.bottom() - 0.5,
            egui::Stroke::new(1.0, colors.separator),
        );
    }
    // The keyboard cursor: the row that arrows, Enter and Space act on.
    let is_cursor = app.global_search.selected_index == Some(source_idx)
        && app.global_search.interaction_target == GlobalSearchInteractionTarget::Results;
    if is_cursor {
        ui.painter().rect_stroke(
            surface,
            5.0,
            egui::Stroke::new(1.0, colors.accent),
            egui::StrokeKind::Inside,
        );
    }

    let path = std::path::Path::new(&full_path);
    let icon_tex = request_icon(
        app,
        ctx,
        path,
        is_dir,
        is_selected || row_hovered,
        icon_request_budget,
    );
    if ui.is_enabled() {
        interactions::maybe_start_drag(
            app,
            ctx,
            &row_resp,
            source_idx,
            ordered_indices,
            is_dir,
            is_renaming,
            actions_rect,
            icon_tex.clone(),
        );
    }

    if !is_renaming && (is_selected || row_hovered) {
        if action_button(
            ui,
            open_rect,
            ui.id().with(("global_search_open_file", source_idx)),
            SettingsIcon::ExternalLink,
            &labels.open,
            is_selected,
        )
        .clicked()
        {
            *activate_result = Some(ResultAction::OpenFile(full_path.clone(), is_dir));
        }
        if action_button(
            ui,
            folder_rect,
            ui.id().with(("global_search_open_folder", source_idx)),
            SettingsIcon::Folder,
            &labels.show_in_folder,
            is_selected,
        )
        .clicked()
        {
            *activate_result = Some(ResultAction::OpenFolder(full_path.clone(), is_dir));
        }
    }

    let icon_size = if compact { 16.0 } else { 20.0 };
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(content.left() + icon_size / 2.0, content.center().y),
        egui::Vec2::splat(icon_size),
    );
    if let Some(icon) = icon_tex {
        ui.painter().image(
            icon.id(),
            icon_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    }

    // Tag mark: the first tag's color, between the icon and the name (as in
    // the list view).
    let tag_ids: Vec<i64> =
        crate::domain::file_tag::tag_ids_for_path(app.tag_assignments_normalized.as_ref(), path)
            .map(|ids| ids.to_vec())
            .unwrap_or_default();
    let first_tag_color = tag_ids.iter().find_map(|id| {
        app.tag_definitions
            .get(id)
            .map(|tag| tag.color.to_color32())
    });
    if let Some(color) = first_tag_color {
        crate::ui::tag_icon::paint_filled(
            ui.painter(),
            egui::pos2(icon_rect.right() + 5.0, content.center().y),
            9.0,
            color,
        );
    }

    let text_left = icon_rect.right() + 10.0 + if first_tag_color.is_some() { 10.0 } else { 0.0 };
    let text_right = open_rect.left() - 8.0;
    let text_width = (text_right - text_left).max(40.0);
    let name_font = egui::FontId::proportional(if compact { 13.0 } else { 13.5 });
    let meta_font = egui::FontId::proportional(11.5);
    let file_type = actions::file_type_label(&full_path, is_dir);
    let folder = path
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned())
        .filter(|parent| !parent.is_empty())
        .unwrap_or_else(|| full_path.clone());
    let meta_color = if is_selected {
        theme::selection_text_color(ui.ctx())
    } else {
        colors.secondary
    };
    let name_top = if compact {
        content.center().y
    } else {
        content.center().y - 9.0
    };

    if is_renaming {
        let rename_rect = egui::Rect::from_min_size(
            egui::pos2(text_left - 3.0, name_top - 11.0),
            egui::vec2(text_width + 3.0, 22.0),
        );
        if let Some(rename_state) = app.global_search.rename_state.as_mut() {
            match rename::render(ui, rename_state, rename_rect, name_font.clone()) {
                rename::RenameInputAction::None => {}
                rename::RenameInputAction::Cancel => {
                    app.global_search.rename_state = None;
                    app.global_search.interaction_target = GlobalSearchInteractionTarget::Results;
                }
                rename::RenameInputAction::Commit(path, new_name) => {
                    app.global_search.rename_state = None;
                    app.global_search.interaction_target = GlobalSearchInteractionTarget::Results;
                    *activate_result = Some(ResultAction::CommitRename(path, new_name));
                }
            }
        }
    } else {
        let highlight = highlight_allowed(app);
        let search = &mut app.global_search;
        let ranges = if highlight {
            search
                .highlighter
                .ranges(&search.query, search.search_mode, &result_name)
        } else {
            std::sync::Arc::from([])
        };
        let name_width = if compact {
            text_width * 0.62
        } else {
            text_width
        };
        let galley = name_text::layout(
            ui,
            &result_name,
            &ranges,
            name_width,
            &name_font,
            is_selected,
        );
        let name_size = galley.size();
        ui.painter().galley(
            egui::pos2(text_left, name_top - name_size.y / 2.0),
            galley,
            colors.text,
        );
        if compact {
            // Type and folder follow the name on the same line.
            let meta_left = text_left + name_size.x + 10.0;
            let meta_width = text_right - meta_left;
            if meta_width > 40.0 {
                let meta = format!("{file_type} · {folder}");
                let meta = crate::ui::views::list_view::truncate_text_middle(
                    &meta, meta_width, &meta_font, ui,
                );
                ui.painter().text(
                    egui::pos2(meta_left, content.center().y),
                    egui::Align2::LEFT_CENTER,
                    meta,
                    meta_font.clone(),
                    meta_color,
                );
            }
        }
    }
    if !compact {
        let type_text = format!("{file_type} · ");
        let type_width = ui
            .painter()
            .layout_no_wrap(type_text.clone(), meta_font.clone(), meta_color)
            .size()
            .x;
        let meta_y = content.center().y + 9.0;
        ui.painter().text(
            egui::pos2(text_left, meta_y),
            egui::Align2::LEFT_CENTER,
            &type_text,
            meta_font.clone(),
            meta_color,
        );
        let folder_width = text_width - type_width;
        if folder_width > 12.0 {
            let folder = crate::ui::views::list_view::truncate_text_middle(
                &folder,
                folder_width,
                &meta_font,
                ui,
            );
            ui.painter().text(
                egui::pos2(text_left + type_width, meta_y),
                egui::Align2::LEFT_CENTER,
                folder,
                meta_font,
                meta_color,
            );
        }
    }

    tooltip::render(
        ui,
        app,
        &row_resp,
        source_idx,
        &full_path,
        &result_name,
        is_dir,
        size,
        &file_type,
        &tag_ids,
        !is_renaming && !pointer_on_actions,
    );

    if row_resp.double_clicked() && !is_renaming {
        *activate_result = Some(ResultAction::OpenFolder(full_path, is_dir));
    }
}
