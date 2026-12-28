//! Hover card of a [`FileEntry`] in the list, column and grid views.

use super::{drive_card, HoverCard, MetaIcon, MetaRow};
use crate::domain::file_entry::FileEntry;
use crate::domain::file_tag::FileTag;
use crate::infrastructure::windows::{format_date, format_metadata_date, format_size};
use crate::ui::components::settings_ui::SettingsIcon;
use crate::ui::components::tag_chips;
use eframe::egui;
use rust_i18n::t;
use rustc_hash::FxHashMap;

/// What a view knows about the hovered entry.
pub(crate) struct EntryCardInput<'a> {
    pub item: &'a FileEntry,
    pub is_recycle_bin: bool,
    /// Icon the view draws for the item (never its thumbnail).
    pub icon: Option<&'a egui::TextureHandle>,
    /// Size already resolved by the view; `None` for folders.
    pub size: Option<u64>,
    /// Thumbnail chosen with [`super::tooltip_thumbnail`].
    pub thumbnail: Option<&'a egui::TextureHandle>,
    pub tag_assignments: &'a FxHashMap<String, Vec<i64>>,
    pub tag_definitions: &'a FxHashMap<i64, FileTag>,
}

pub(crate) fn entry_card<'a>(ctx: &egui::Context, input: EntryCardInput<'a>) -> HoverCard<'a> {
    let item = input.item;
    let name = crate::ui::components::item_slot::display_name_for_item(item);
    if let Some(drive) = &item.drive_info {
        return drive_card(name, drive, input.icon);
    }

    let mut rows = Vec::with_capacity(2);
    if input.is_recycle_bin {
        let deleted = if item.modified > 0 {
            format_date(item.modified)
        } else {
            item.deletion_date()
                .map(format_metadata_date)
                .unwrap_or_else(|| "-".to_string())
        };
        rows.push(MetaRow::new(
            Some(MetaIcon::Deleted),
            &t!("list_view.date_deleted"),
            deleted,
        ));
    } else {
        rows.push(MetaRow::new(
            Some(MetaIcon::Modified),
            &t!("list_view.date_modified"),
            format_date(item.modified),
        ));
        if let Some(created) = item.created {
            rows.push(MetaRow::new(
                Some(MetaIcon::Created),
                &t!("file_info.date_created"),
                format_date(created),
            ));
        }
    }

    // Recycle Bin paths are virtual; their parent is not a real location.
    let location = (!input.is_recycle_bin)
        .then(|| item.path.parent())
        .flatten()
        .map(|parent| parent.to_string_lossy().into_owned())
        .filter(|parent| !parent.is_empty());

    HoverCard {
        name,
        icon: input.icon,
        fallback_icon: if item.is_dir && !item.is_archive() {
            SettingsIcon::Folder
        } else {
            SettingsIcon::File
        },
        kind: crate::ui::preview_panel::ts_preview::row_label(ctx, &item.path)
            .filter(|_| !item.is_dir)
            .map_or_else(
                || crate::domain::file_entry::get_file_type_string(item),
                String::from,
            ),
        size: input.size.map(format_size),
        thumbnail: input.thumbnail,
        location,
        rows,
        tags: tag_chips::for_item(item, input.tag_assignments, input.tag_definitions),
    }
}

/// Thumbnail of a media file that the thumbnail system already holds in
/// `texture_cache`. Never requests one.
pub(crate) fn cached_media_thumbnail(
    ctx: &egui::Context,
    item: &FileEntry,
    texture_cache: &mut lru::LruCache<std::path::PathBuf, egui::TextureHandle>,
) -> Option<egui::TextureHandle> {
    if item.is_dir
        || !crate::ui::preview_panel::ts_preview::known_media(ctx, item)
        || !crate::ui::media_previews::thumbnails_enabled(ctx)
    {
        return None;
    }
    texture_cache.get(&item.path).cloned()
}
