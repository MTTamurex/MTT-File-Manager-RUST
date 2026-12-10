//! Maps drives, network roots and known folders to pack icons.

use super::IconId;
use crate::infrastructure::windows::system_info::DriveType;
use std::path::Path;

/// `X:` when `path` is a drive root (with or without `\\?\` and a trailing slash).
fn drive_root(path: &str) -> Option<&str> {
    let trimmed = path
        .strip_prefix(r"\\?\")
        .unwrap_or(path)
        .trim_end_matches(['\\', '/']);
    let bytes = trimmed.as_bytes();
    (bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':').then_some(trimmed)
}

pub(crate) fn drive_icon(drive_type: DriveType) -> IconId {
    match drive_type {
        DriveType::Removable => IconId::DriveRemovable,
        DriveType::Cdrom => IconId::DriveOptical,
        DriveType::Remote => IconId::DriveNetwork,
        DriveType::Fixed | DriveType::RamDisk | DriveType::Unknown => IconId::Drive,
    }
}

fn special_folder_icon(key: &str) -> IconId {
    match key {
        "desktop" => IconId::Desktop,
        "documents" => IconId::Documents,
        "downloads" => IconId::Downloads,
        "music" => IconId::Music,
        "pictures" => IconId::Pictures,
        "videos" => IconId::Videos,
        "onedrive" => IconId::Cloud,
        _ => IconId::Folder,
    }
}

/// Pack icon for a folder-like location: drive, network root, known folder or plain folder.
pub(crate) fn location_icon(path: &str) -> IconId {
    if let Some(drive) = drive_root(path) {
        return drive_icon(crate::ui::sidebar::get_cached_drive_type(&format!(
            "{drive}\\"
        )));
    }
    let path = Path::new(path);
    if crate::domain::network_path::is_network_location_root(path) {
        return IconId::Network;
    }
    crate::infrastructure::onedrive::special_folder_key(path)
        .map(special_folder_icon)
        .unwrap_or(IconId::Folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_types_map_to_drive_icons() {
        assert_eq!(drive_icon(DriveType::Fixed), IconId::Drive);
        assert_eq!(drive_icon(DriveType::Removable), IconId::DriveRemovable);
        assert_eq!(drive_icon(DriveType::Cdrom), IconId::DriveOptical);
        assert_eq!(drive_icon(DriveType::Remote), IconId::DriveNetwork);
        assert_eq!(drive_icon(DriveType::Unknown), IconId::Drive);
    }

    #[test]
    fn drive_roots_are_detected() {
        assert_eq!(drive_root("C:\\"), Some("C:"));
        assert_eq!(drive_root(r"\\?\D:\"), Some("D:"));
        assert_eq!(drive_root("E:"), Some("E:"));
        assert_eq!(drive_root(r"C:\Folder"), None);
    }

    #[test]
    fn network_roots_special_and_plain_folders() {
        assert_eq!(location_icon(r"\\server\share"), IconId::Network);
        assert_eq!(location_icon(r"C:\Library\Folder"), IconId::Folder);
        assert_eq!(special_folder_icon("downloads"), IconId::Downloads);
        assert_eq!(special_folder_icon("onedrive"), IconId::Cloud);
        assert_eq!(special_folder_icon("saved_games"), IconId::Folder);
    }
}
