use std::path::PathBuf;

use crate::domain::special_paths::{is_virtual_path, COMPUTER_VIEW_ID};
use crate::infrastructure::onedrive;

impl super::ImageViewerApp {
    /// The active tab and both panes have their final paths. Let the normal
    /// generation-aware loader run during the hidden geometry and font passes.
    pub(super) fn start_initial_folder(&mut self) {
        use super::folder_timestamp_state::{ReadLane, RefreshReason};

        let path = &self.navigation_state.current_path;
        if path.is_empty() || is_virtual_path(path) {
            return;
        }
        let folder = std::path::Path::new(path);
        if crate::domain::network_path::unc_server_name(path).is_none() {
            // Preserve startup dates for shares as well as local folders.
            // Keep shares and unknown volumes off the local queue without
            // probing a drive on the main thread.
            let lane = match crate::infrastructure::io_priority::try_is_virtual(folder) {
                Some(false) => ReadLane::Local,
                _ => ReadLane::Virtual,
            };
            self.folder_timestamps.request(
                folder,
                RefreshReason::Missing,
                std::time::Instant::now(),
                lane,
            );
        }
        // A pinned tab or an integrated shell request may have already
        // installed the watcher and submitted this folder to the load pool.
        if self.loaded_path != *path {
            self.watch_current_folder();
            self.load_folder(false);
        }
    }
}

pub(crate) fn is_valid_startup_folder_path(path: &str) -> bool {
    if path == COMPUTER_VIEW_ID || crate::domain::special_paths::is_tag_view_path(path) {
        return true;
    }

    if path.is_empty() || path.starts_with("shell:") || is_virtual_path(path) {
        return false;
    }

    if crate::infrastructure::windows::network_locations::is_network_target(std::path::Path::new(
        path,
    )) {
        return true; // Availability is checked by the background share loader.
    }

    // fast_is_dir rejects INVALID_FILE_ATTRIBUTES as well as files.
    onedrive::fast_is_dir(std::path::Path::new(path))
}

pub(crate) fn is_valid_saved_tab_path(path: &str) -> bool {
    if path == crate::domain::special_paths::RECYCLE_BIN_VIEW_ID {
        return true;
    }

    let path_buf = PathBuf::from(path);
    if let Some((archive_file, _)) = crate::domain::file_entry::split_archive_path(&path_buf) {
        if onedrive::fast_path_exists(&archive_file) && !onedrive::fast_is_dir(&archive_file) {
            return true;
        }
    }
    if path_buf
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(crate::domain::file_entry::is_archive_extension)
        && onedrive::fast_path_exists(&path_buf)
        && !onedrive::fast_is_dir(&path_buf)
    {
        return true;
    }

    is_valid_startup_folder_path(path)
}

pub(crate) fn validate_requested_folder(folder: PathBuf) -> Result<String, ()> {
    if let Some(target) =
        crate::infrastructure::windows::network_locations::resolve_network_location_target(&folder)
    {
        return Ok(target.to_string_lossy().into_owned());
    }
    let path = folder.to_string_lossy().into_owned();
    is_valid_startup_folder_path(&path)
        .then_some(path)
        .ok_or(())
}

#[cfg(test)]
mod tests {
    use super::is_valid_saved_tab_path;

    #[test]
    fn network_server_tabs_restore_without_filesystem_attributes() {
        for path in [r"\\server", r"\\server\"] {
            assert!(super::is_valid_startup_folder_path(path));
            assert!(is_valid_saved_tab_path(path));
        }
    }

    #[test]
    fn saved_tabs_accept_existing_archive_roots_and_entries() {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("sample.zip");
        std::fs::write(&archive, b"archive").unwrap();
        let archive_path = archive.to_string_lossy().into_owned();
        let archive_entry = format!(r"{archive_path}\folder");

        assert!(is_valid_saved_tab_path(&archive_path));
        assert!(is_valid_saved_tab_path(&archive_entry));
    }

    #[test]
    fn saved_tabs_reject_missing_archive_files() {
        let temp = tempfile::tempdir().unwrap();
        let archive_entry = temp.path().join("missing.zip").join("folder");
        let directory_named_like_archive = temp.path().join("folder.zip");
        std::fs::create_dir(&directory_named_like_archive).unwrap();
        let directory_inside_archive_named_folder = directory_named_like_archive.join("inside");
        std::fs::create_dir(&directory_inside_archive_named_folder).unwrap();

        assert!(!is_valid_saved_tab_path(&archive_entry.to_string_lossy()));
        assert!(is_valid_saved_tab_path(
            &directory_named_like_archive.to_string_lossy()
        ));
        assert!(is_valid_saved_tab_path(
            &directory_inside_archive_named_folder.to_string_lossy()
        ));
    }
}
