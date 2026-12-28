//! The selected item's own icon for the panel header, from the same sources
//! the list uses: computer, drive and Recycle Bin icons, registered folder
//! icons and the shell or icon-pack icon of a file.

use super::inspector::header::Viewer;
use crate::domain::file_entry::{is_path_inside_archive, FileEntry, IconSize};
use crate::domain::icon_area::IconArea;
use crate::domain::special_paths::{COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID};
use crate::ui::components::settings_ui::SettingsIcon;
use crate::ui::icon_loader::IconLoader;
use eframe::egui;

/// Documents, Pictures, cloud roots… use their registered icon; the Recycle
/// Bin, system, virtual and shell locations keep the plain folder icon.
fn uses_registered_icon(file: &FileEntry, is_recycle_bin_view: bool, loader: &IconLoader) -> bool {
    let path_text = file.path.to_string_lossy();
    let is_plain = is_recycle_bin_view
        || crate::domain::special_paths::is_virtual_path(&path_text)
        || crate::infrastructure::windows::is_windows_system_path(&path_text)
        || crate::infrastructure::windows::shell_folder::is_shell_navigation_path(
            &file.path,
            file.is_dir,
        );
    !is_plain
        && (loader.has_registered_folder_icon(&path_text)
            || crate::infrastructure::onedrive::is_special_icon_folder(&file.path))
}

pub(super) struct ItemIcon {
    pub texture: Option<egui::TextureHandle>,
    pub symbol: SettingsIcon,
}

/// `has_preview`: the panel shows the item's content, so the large shell
/// icon (only needed in place of a preview) is not requested.
pub(super) fn resolve(
    ctx: &egui::Context,
    file: &FileEntry,
    is_recycle_bin_view: bool,
    loader: &mut IconLoader,
    has_preview: bool,
) -> ItemIcon {
    let path_text = file.path.to_string_lossy();
    if file.name == COMPUTER_VIEW_ID {
        return ItemIcon {
            texture: loader.ensure_computer_icon(ctx),
            symbol: SettingsIcon::Display,
        };
    }
    if file.drive_info.is_some() {
        return ItemIcon {
            texture: loader.get_or_load_drive_icon(ctx, IconArea::ListPlaces, &path_text),
            symbol: SettingsIcon::Drive,
        };
    }
    if is_recycle_bin_view && file.name == RECYCLE_BIN_VIEW_ID {
        return ItemIcon {
            texture: loader.ensure_recycle_bin_icon(ctx, IconArea::ListPlaces),
            symbol: SettingsIcon::RecycleBin,
        };
    }
    if file.is_dir && !file.is_archive() {
        let texture = if uses_registered_icon(file, is_recycle_bin_view, loader) {
            loader
                .get_or_load_registered_folder_icon(ctx, IconArea::Folders, &path_text)
                .or_else(|| loader.get_or_load_folder_path_icon(ctx, IconArea::Folders, &path_text))
                .or_else(|| loader.folder_icon().cloned())
        } else {
            loader.folder_icon().cloned()
        };
        return ItemIcon {
            texture,
            symbol: SettingsIcon::Folder,
        };
    }

    // Files and archives (archives use their file icon, not a folder icon).
    let texture = loader
        .get_or_load_icon_sized(ctx, &file.path, IconSize::Jumbo, false, false)
        .or_else(|| {
            // Alternate extensions are shared shell icons. A per-file Jumbo
            // extraction would fill a different key with the original icon.
            if !has_preview && super::ts_preview::shell_icon_path(ctx, &file.path) == file.path {
                loader.enqueue_jumbo_icon(&file.path, is_path_inside_archive(&file.path));
            }
            loader.get_or_load_icon_sized(ctx, &file.path, IconSize::Large, false, false)
        });
    ItemIcon {
        texture,
        symbol: SettingsIcon::File,
    }
}

/// Viewer the header icon opens when the panel has no preview of the file.
pub(super) fn viewer_for(file: &FileEntry) -> Option<Viewer> {
    if (file.is_dir && !file.is_archive()) || is_path_inside_archive(&file.path) {
        return None;
    }
    let extension = file.path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if extension.eq_ignore_ascii_case("pdf") {
        Some(Viewer::Pdf)
    } else if crate::docx_viewer::is_docx_extension(extension) {
        Some(Viewer::Docx)
    } else if crate::xlsx_viewer::is_xlsx_extension(extension) {
        Some(Viewer::Xlsx)
    } else if crate::infrastructure::windows::is_image_extension(extension) {
        Some(Viewer::Image)
    } else if crate::text_viewer::is_text_extension(extension) {
        Some(Viewer::Text)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn viewer_follows_the_extension_and_skips_archive_contents() {
        let file = |path: &str| FileEntry::from_path(PathBuf::from(path), false);
        assert_eq!(viewer_for(&file("report.pdf")), Some(Viewer::Pdf));
        assert_eq!(viewer_for(&file("sheet.xlsx")), Some(Viewer::Xlsx));
        assert_eq!(viewer_for(&file("tool.exe")), None);
        assert_eq!(viewer_for(&file("archive.zip\\inner\\report.pdf")), None);
    }
}
