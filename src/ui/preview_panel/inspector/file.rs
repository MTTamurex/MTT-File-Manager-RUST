//! Body of a file (and of an archive): size, General, then the media
//! sections when metadata was read.

use super::section::Blocks;
use super::style::field;
use super::summary::{hero, tiles, Tile};
use super::{media, LiveSize};
use crate::domain::file_entry::FileEntry;
use crate::infrastructure::windows::{
    format_date, format_metadata_date, format_size, MediaMetadata,
};
use crate::ui::components::settings_ui::SettingsIcon;
use eframe::egui;
use rust_i18n::t;

pub(crate) struct FileDetails<'a> {
    pub file: &'a FileEntry,
    pub metadata: Option<&'a MediaMetadata>,
    pub is_metadata_loading: bool,
    /// A deletion that includes this file is running.
    pub is_size_suspended: bool,
    /// The panel shows a preview just above: summary tiles join it.
    pub follows_preview: bool,
}

#[derive(Clone, Copy)]
struct LiveFileStat {
    checked_at: f64,
    size: u64,
}

/// Size kept current while the file grows, checked at most once a second.
fn resolve_live_file_size(
    ui: &egui::Ui,
    file: &FileEntry,
    is_metadata_loading: bool,
    live: &mut LiveSize<'_>,
) -> u64 {
    if file.is_dir && !file.is_archive() {
        return file.size;
    }

    if is_metadata_loading && file.is_media() {
        return file.size;
    }

    let now = ui.input(|i| i.time);
    let cache_id = egui::Id::new("preview_live_file_size").with(&file.path);
    let mut resolved = file.size;

    ui.ctx().data_mut(|d| {
        let mut state = d
            .get_temp::<LiveFileStat>(cache_id)
            .unwrap_or(LiveFileStat {
                checked_at: -10.0,
                size: file.size,
            });

        if (now - state.checked_at) >= 1.0 {
            state.size = crate::app::live_file_size::resolve_cached_or_enqueue_live_file_size(
                &file.path,
                file.modified,
                file.size,
                live.cache,
                live.loading,
                live.sender,
            );
            state.checked_at = now;
            d.insert_temp(cache_id, state);
        }

        resolved = state.size;
    });

    resolved
}

/// "Type" value of a file or archive.
fn type_text(ctx: &egui::Context, file: &FileEntry) -> String {
    if file.is_dir {
        return crate::domain::file_entry::archive_type_label(&file.name)
            .unwrap_or_else(|| t!("file_info.folder").to_string());
    }
    if crate::infrastructure::windows::mpeg_ts::has_ts_extension(&file.path) {
        use crate::ui::preview_panel::ts_preview::{self, Status};
        if let Some(label) = ts_preview::status(ctx, file).and_then(Status::label) {
            return label.into();
        }
    }
    let ext = file
        .path
        .extension()
        .map(|e| e.to_string_lossy().to_uppercase())
        .unwrap_or_else(|| t!("file_info.file_unknown").to_string());
    t!("file_info.file_generic", ext = ext).to_string()
}

/// Modified and created dates; a Recycle Bin item shows when it was deleted.
pub(crate) fn date_rows(file: &FileEntry) -> Vec<(String, String)> {
    if file.is_recycle_item() {
        let value = if file.modified > 0 {
            format_date(file.modified)
        } else {
            file.deletion_date()
                .map(format_metadata_date)
                .unwrap_or_else(|| "-".to_string())
        };
        return vec![(field(t!("file_info.date_deleted")), value)];
    }
    let mut rows = vec![(
        field(t!("file_info.date_modified")),
        format_date(file.modified),
    )];
    if let Some(created) = file.created {
        rows.push((field(t!("file_info.date_created")), format_date(created)));
    }
    rows
}

/// The size, as a tile next to duration and resolution when the media
/// metadata gives them (these sit right under a preview).
fn media_summary(details: &FileDetails<'_>) -> Vec<Tile> {
    if details.is_metadata_loading {
        Vec::new()
    } else {
        media::summary_tiles(details.metadata)
    }
}

/// The summary is a row of tiles that belongs with the preview above it.
pub(crate) fn summary_follows_preview(details: &FileDetails<'_>) -> bool {
    details.follows_preview && !media_summary(details).is_empty()
}

/// Size of the file: a large figure, or tiles with the media summary.
pub(crate) fn render_summary(
    ui: &mut egui::Ui,
    blocks: &mut Blocks,
    details: &FileDetails<'_>,
    live: &mut LiveSize<'_>,
) {
    let size = if details.is_size_suspended {
        t!("file_info.size_suspended_deletion").to_string()
    } else {
        format_size(resolve_live_file_size(
            ui,
            details.file,
            details.is_metadata_loading,
            live,
        ))
    };

    let media_tiles = media_summary(details);
    if media_tiles.is_empty() {
        blocks.start(ui);
        hero(ui, &size, &t!("inspector.file_size"));
    } else {
        if details.follows_preview {
            blocks.start_attached(ui);
        } else {
            blocks.start(ui);
        }
        let mut items = vec![Tile::new(size, field(t!("file_info.size")))];
        items.extend(media_tiles);
        tiles(ui, &items, 3);
    }
}

/// General, then the media sections.
pub(crate) fn render_sections(ui: &mut egui::Ui, blocks: &mut Blocks, details: &FileDetails<'_>) {
    let file = details.file;
    let mut general = vec![(field(t!("file_info.type")), type_text(ui.ctx(), file))];
    if details.is_metadata_loading {
        general.extend(date_rows(file));
        general.push((
            field(t!("file_info.metadata")),
            t!("file_info.metadata_loading").to_string(),
        ));
    } else {
        let media_general = media::general_rows(details.metadata);
        // The format reads best right after the type.
        let (format, others): (Vec<_>, Vec<_>) = media_general
            .into_iter()
            .partition(|(label, _)| *label == field(t!("file_info.format")));
        general.extend(format);
        general.extend(date_rows(file));
        general.extend(others);
    }
    blocks.rows(
        ui,
        SettingsIcon::Info,
        &t!("inspector.section_general"),
        &general,
    );

    if !details.is_metadata_loading {
        media::sections(ui, blocks, file, details.metadata);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn type_names_files_by_extension() {
        let file = FileEntry::from_path(PathBuf::from("tool.exe"), false);
        assert_eq!(
            type_text(&egui::Context::default(), &file),
            t!("file_info.file_generic", ext = "EXE")
        );
    }

    #[test]
    fn ts_type_follows_the_signature_in_the_panel() {
        use crate::ui::preview_panel::ts_preview::{self, Status};
        let ctx = egui::Context::default();
        let file = FileEntry::from_path("file.TS".into(), false);
        ts_preview::set_status(&ctx, &file, Status::Text);
        assert_eq!(type_text(&ctx, &file), "TypeScript");
        ts_preview::set_status(&ctx, &file, Status::Video);
        assert_eq!(type_text(&ctx, &file), "MPEG-TS");
    }

    #[test]
    fn dates_show_created_only_when_known() {
        let mut file = FileEntry::from_path(PathBuf::from("file.txt"), false);
        file.created = None;
        assert_eq!(date_rows(&file).len(), 1);
        file.created = Some(1);
        assert_eq!(date_rows(&file).len(), 2);
    }
}
