//! React when folder sizes become unavailable or available on some drives.

use crate::app::state::ImageViewerApp;

impl ImageViewerApp {
    /// Runs every frame. Drives lose folder sizes when their indexing is
    /// turned off and the folder-size setting for unindexed drives is off;
    /// they get them back when either is turned on. Indexing changes from
    /// any window arrive through the service; folder-size setting changes
    /// from another window arrive through `reload_folder_size_policy`.
    pub(crate) fn sync_folder_size_availability(&mut self) {
        let unavailable = crate::infrastructure::folder_size_policy::unavailable_mask();
        let previous = std::mem::replace(&mut self.folder_size_unavailable_drives, unavailable);
        if unavailable == previous {
            return;
        }
        if unavailable & !previous != 0 {
            // Stop scans that were started before the drive lost folder sizes.
            self.folder_size_state.cancel_batch();
        }
        // Re-sorts by size with the folders that can have a size now, and
        // requests the sizes of folders that became available.
        self.sort_items();
    }

    /// Picks up a folder-size setting saved by another window. Each window is
    /// its own process, so the setting is read again when this one regains
    /// focus, which is when the user comes back from that other window.
    pub(crate) fn reload_folder_size_policy(&mut self) {
        // A change of this window not written yet must not be undone.
        if self.folder_size_policy_dirty {
            return;
        }
        let saved = self
            .app_state_db
            .get_preference(crate::infrastructure::folder_size_policy::PREFERENCE_KEY)
            .unwrap_or_default();
        crate::infrastructure::folder_size_policy::set(
            crate::infrastructure::folder_size_policy::FolderSizeDrives::from_preference(&saved),
        );
    }
}
