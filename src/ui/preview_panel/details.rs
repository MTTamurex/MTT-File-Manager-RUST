//! What the panel says about the selected item: the header's title, location
//! and actions, and which body (This PC, drive, folder, listing or file)
//! follows the preview.

use super::actions::PreviewPanelAction;
use super::inspector::folder::FolderSize;
use super::inspector::header::{Button, Subtitle};
use super::inspector::section::Blocks;
use super::inspector::{computer, drive, file, folder, LiveSize};
use crate::domain::file_entry::{is_path_inside_archive, FileEntry};
use crate::domain::special_paths::{COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID};
use crate::infrastructure::windows::MediaMetadata;
use crate::ui::components::settings_ui::SettingsIcon;
use eframe::egui;
use rust_i18n::t;
use std::path::PathBuf;

fn is_tag_view(file: &FileEntry) -> bool {
    crate::domain::special_paths::tag_id_from_view_path(&file.path.to_string_lossy()).is_some()
}

/// The searched folder of a search results view.
fn search_base(file: &FileEntry) -> Option<PathBuf> {
    crate::domain::special_paths::search_base_from_view_path(&file.path.to_string_lossy())
        .map(PathBuf::from)
}

pub(super) fn title(file: &FileEntry) -> String {
    if file.name == COMPUTER_VIEW_ID {
        t!("nav.computer").to_string()
    } else if file.name == RECYCLE_BIN_VIEW_ID {
        t!("nav.recycle_bin").to_string()
    } else {
        crate::ui::components::item_slot::display_name_for_item(file).to_string()
    }
}

/// Folder that holds the item, for the clickable location trail. Virtual
/// views, drives and archive contents have none; a Recycle Bin item shows
/// where it was deleted from.
fn location(file: &FileEntry) -> Option<PathBuf> {
    if let Some(base) = search_base(file) {
        return Some(base);
    }
    if is_tag_view(file)
        || file.name == COMPUTER_VIEW_ID
        || file.name == RECYCLE_BIN_VIEW_ID
        || file.drive_info.is_some()
        || is_path_inside_archive(file.path())
    {
        return None;
    }
    let parent = if file.is_recycle_item() {
        file.recycle_original_path()
            .and_then(|path| path.parent().map(|parent| parent.to_path_buf()))
    } else {
        file.path.parent().map(|parent| parent.to_path_buf())
    };
    parent.filter(|path| !path.as_os_str().is_empty())
}

pub(super) fn subtitle(file: &FileEntry) -> Subtitle {
    if file.name == COMPUTER_VIEW_ID {
        let name = &crate::infrastructure::windows::get_system_spec().device_name;
        return if name.is_empty() {
            Subtitle::None
        } else {
            Subtitle::Text(name.clone())
        };
    }
    if let Some(drive) = file.drive_info.as_ref() {
        return match drive.model.as_ref().filter(|model| !model.is_empty()) {
            Some(model) => Subtitle::Text(model.clone()),
            None => Subtitle::None,
        };
    }
    location(file).map_or(Subtitle::None, Subtitle::Location)
}

/// Disk usage analyzer of a local NTFS drive.
pub(super) fn analyze_button(file: &FileEntry) -> Option<Button> {
    let drive = file.drive_info.as_ref()?;
    if !crate::application::disk_analysis_policy::supports_disk_analysis(
        &file.path,
        drive.drive_type,
        &drive.file_system,
    ) {
        return None;
    }
    let letter = file
        .path
        .to_string_lossy()
        .chars()
        .next()
        .filter(|c| c.is_ascii_alphabetic())?
        .to_ascii_uppercase();
    Some(Button {
        icon: SettingsIcon::DiskAnalysis,
        tooltip: t!("disk_analysis.analyze").to_string(),
        action: PreviewPanelAction::AnalyzeDrive(letter),
    })
}

pub(super) struct Body<'a> {
    pub file: &'a FileEntry,
    pub metadata: Option<&'a MediaMetadata>,
    pub is_metadata_loading: bool,
    pub folder_size: FolderSize,
    pub listing_counts: Option<(usize, usize)>,
    pub computer_storage: Option<(u64, u64)>,
    pub follows_preview: bool,
}

/// The body of a plain file (not a view, drive, folder or This PC).
fn file_details<'a>(body: &Body<'a>) -> Option<file::FileDetails<'a>> {
    let item = body.file;
    let is_listing = is_tag_view(item) || search_base(item).is_some();
    let is_file = !is_listing
        && item.name != COMPUTER_VIEW_ID
        && item.drive_info.is_none()
        && !(item.is_dir && !item.is_archive());
    is_file.then_some(file::FileDetails {
        file: item,
        metadata: body.metadata,
        is_metadata_loading: body.is_metadata_loading,
        is_size_suspended: body.folder_size.is_suspended,
        follows_preview: body.follows_preview,
    })
}

/// Draws the size, duration and resolution tiles of a media file under its
/// preview, in the part of the panel that does not scroll. Returns whether
/// it did, so [`render_body`] leaves them out.
pub(super) fn render_pinned_summary(
    ui: &mut egui::Ui,
    blocks: &mut Blocks,
    body: &Body<'_>,
    live: &mut LiveSize<'_>,
) -> bool {
    let Some(details) = file_details(body) else {
        return false;
    };
    if !file::summary_follows_preview(&details) {
        return false;
    }
    file::render_summary(ui, blocks, &details, live);
    true
}

/// `summary_pinned`: the file's summary is already drawn above.
pub(super) fn render_body(
    ui: &mut egui::Ui,
    blocks: &mut Blocks,
    body: &Body<'_>,
    live: &mut LiveSize<'_>,
    summary_pinned: bool,
) -> Option<PreviewPanelAction> {
    let item = body.file;
    if let Some(details) = file_details(body) {
        if !summary_pinned {
            file::render_summary(ui, blocks, &details, live);
        }
        file::render_sections(ui, blocks, &details);
        return None;
    }
    let tag_view = is_tag_view(item);
    if tag_view || search_base(item).is_some() {
        folder::render_listing(ui, blocks, tag_view, body.listing_counts);
        None
    } else if item.name == COMPUTER_VIEW_ID {
        let spec = crate::infrastructure::windows::get_system_spec();
        computer::render(ui, blocks, spec, body.computer_storage);
        None
    } else if let Some(info) = item.drive_info.as_ref() {
        drive::render(ui, blocks, info);
        None
    } else {
        folder::render(
            ui,
            blocks,
            item,
            &body.folder_size,
            item.name == RECYCLE_BIN_VIEW_ID,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_is_the_parent_folder_and_absent_for_virtual_items() {
        let file = FileEntry::from_path(PathBuf::from("C:\\Folder\\file.txt"), false);
        assert_eq!(location(&file), Some(PathBuf::from("C:\\Folder")));
        let mut computer = FileEntry::from_path(PathBuf::from("computer"), true);
        computer.name = COMPUTER_VIEW_ID.to_string();
        assert_eq!(location(&computer), None);
        let inside = FileEntry::from_path(PathBuf::from("C:\\archive.zip\\file.txt"), false);
        assert_eq!(location(&inside), None);
    }
}
