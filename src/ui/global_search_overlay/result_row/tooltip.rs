use crate::app::state::ImageViewerApp;
use crate::ui::components::settings_ui::SettingsIcon;
use crate::ui::views::file_tooltip::{self, MetaIcon, MetaRow};
use eframe::egui;
use rust_i18n::t;

use super::super::actions;

const TOOLTIP_DELAY_SECS: f32 = crate::ui::views::common::TOOLTIP_DELAY_SECS;

#[allow(clippy::too_many_arguments)]
pub(super) fn render(
    ui: &mut egui::Ui,
    app: &mut ImageViewerApp,
    response: &egui::Response,
    source_index: usize,
    full_path: &str,
    result_name: &str,
    is_directory: bool,
    size: u64,
    file_type: &str,
    tag_ids: &[i64],
    icon: Option<&egui::TextureHandle>,
    enabled: bool,
) {
    let hover_id = egui::Id::new("global_search_hover_start").with(full_path);
    // Like the file views: no tooltip while the context menu is open.
    if !response.hovered()
        || !enabled
        || !app.explorer_preferences.hover_preview
        || crate::ui::context_menu::should_suppress_tooltips(ui.ctx())
    {
        ui.ctx().data_mut(|data| data.remove::<f64>(hover_id));
        return;
    }

    let current_time = ui.input(|input| input.time);
    let hover_start_time = ui
        .ctx()
        .data_mut(|data| *data.get_temp_mut_or_insert_with(hover_id, || current_time));
    let hover_duration = (current_time - hover_start_time) as f32;
    if hover_duration < TOOLTIP_DELAY_SECS {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f32(
                TOOLTIP_DELAY_SECS - hover_duration + 0.01,
            ));
        return;
    }

    let dates = app
        .global_search
        .tooltip_timestamps(source_index, full_path);
    let size_text = if is_directory {
        None
    } else {
        actions::resolve_result_size(app, full_path, is_directory, size)
            .map(crate::infrastructure::windows::format_size)
    };
    // Result rows draw icons only, so an available thumbnail is never redundant.
    let thumbnail =
        file_tooltip::tooltip_thumbnail(false, || resolve_thumbnail(app, full_path, is_directory));
    let mut rows = vec![MetaRow::new(
        Some(MetaIcon::Modified),
        &t!("file_info.date_modified"),
        crate::infrastructure::windows::format_date(dates.modified),
    )];
    if let Some(created_ts) = dates.created {
        rows.push(MetaRow::new(
            Some(MetaIcon::Created),
            &t!("file_info.date_created"),
            crate::infrastructure::windows::format_date(created_ts),
        ));
    }
    // The row truncates the folder; the card shows it whole.
    let location = std::path::Path::new(full_path)
        .parent()
        .map(|folder| folder.to_string_lossy().into_owned())
        .filter(|folder| !folder.is_empty());
    let card = file_tooltip::HoverCard {
        name: std::borrow::Cow::Borrowed(result_name),
        icon,
        fallback_icon: if is_directory {
            SettingsIcon::Folder
        } else {
            SettingsIcon::File
        },
        kind: file_type.to_string(),
        size: size_text,
        thumbnail: thumbnail.as_ref(),
        location,
        rows,
        tags: file_tooltip::resolve_tags(tag_ids, &app.tag_definitions),
    };
    file_tooltip::show(ui, response.id, &card);
}

fn resolve_thumbnail(
    app: &mut ImageViewerApp,
    full_path: &str,
    is_directory: bool,
) -> Option<egui::TextureHandle> {
    if is_directory || !app.show_thumbnails {
        return None;
    }
    let path = std::path::PathBuf::from(full_path);
    use crate::ui::preview_panel::ts_preview::{self, Status};
    let is_media = if crate::infrastructure::windows::mpeg_ts::has_ts_extension(&path) {
        ts_preview::for_path(&app.ui_ctx, &path) == Some(Status::Video)
    } else {
        path.extension().is_some_and(|ext| {
            crate::infrastructure::windows::is_media_extension(&ext.to_string_lossy())
        })
    };
    if !is_media {
        return None;
    }
    if let Some(texture) = app.cache_manager.get_thumbnail(&path) {
        return Some(texture.clone());
    }
    // The tooltip worker reads the latest row without a source version.
    if app.disk_cache.ts_thumbnail_is_stale(&path) {
        return None;
    }
    if let Some(texture) = app.global_search.tooltip_texture_cache.get(full_path) {
        return Some(texture.clone());
    }
    app.global_search.request_tooltip_thumbnail(full_path);
    None
}
