//! Files of the app's own data folders, shown while browsing them.
//!
//! Watcher events there never reload the listing: the reload itself writes to
//! those folders again and would keep reloading. A changed file only has its
//! size read again, in the background and at most once a second.

use crate::app::state::ImageViewerApp;
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

impl ImageViewerApp {
    /// `path` changed inside the current folder, which is one of the app's
    /// data folders: read its size again without reloading the listing.
    pub(super) fn note_app_data_file_change(&mut self, path: &Path) {
        let path_norm = Self::normalize_for_match(path);
        let Some(listed_mtime_secs) = self
            .all_items
            .iter()
            .find(|item| !item.is_dir && Self::normalize_for_match(&item.path) == path_norm)
            .map(|item| item.modified)
        else {
            return;
        };
        let changed_at_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let due_in = crate::app::live_file_size::note_unlisted_file_change(
            path,
            listed_mtime_secs,
            changed_at_secs,
            &mut self.live_file_size_cache,
            &mut self.live_file_size_loading,
            Instant::now(),
        );
        self.ui_ctx.request_repaint_after(due_in);
    }
}

/// The current folder is one of the app's data folders.
pub(super) fn current_folder_is_app_data(
    current_path_norm: &str,
    internal_cache_root_norm: Option<&str>,
    internal_cache_root_prefix: Option<&str>,
) -> bool {
    internal_cache_root_norm.is_some_and(|root| current_path_norm == root)
        || internal_cache_root_prefix.is_some_and(|prefix| current_path_norm.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::current_folder_is_app_data;

    #[test]
    fn only_the_data_folder_and_its_subfolders_count() {
        let root = Some(r"c:\users\user\appdata\local\app");
        let prefix = Some(r"c:\users\user\appdata\local\app\");
        assert!(current_folder_is_app_data(
            r"c:\users\user\appdata\local\app",
            root,
            prefix
        ));
        assert!(current_folder_is_app_data(
            r"c:\users\user\appdata\local\app\thumbnails",
            root,
            prefix
        ));
        assert!(!current_folder_is_app_data(
            r"c:\users\user\appdata\local\application",
            root,
            prefix
        ));
        assert!(!current_folder_is_app_data(
            r"c:\users\user\appdata\local",
            root,
            prefix
        ));
        assert!(!current_folder_is_app_data(r"c:\any", None, None));
    }
}
