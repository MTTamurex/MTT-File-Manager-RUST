use super::super::cover_updates::CoverUpdate;
use crate::app::state::ImageViewerApp;
use std::collections::HashSet;
use std::path::PathBuf;

impl ImageViewerApp {
    pub(super) fn handle_missing_cover_sources(&mut self, missing_paths: Vec<PathBuf>) -> bool {
        if missing_paths.is_empty() {
            return false;
        }
        let missing = missing_paths.into_iter().collect();
        let mut affected = HashSet::new();
        CoverUpdate::Missing(&missing).apply(self, |item| {
            affected.insert(item.path.clone());
        });
        for folder in &affected {
            // The resolver can no longer compare the new cover to the old hint.
            self.invalidate_listed_folder_preview(folder);
            self.remove_folder_cover_without_blocking(folder, true);
        }
        !affected.is_empty()
    }

    /// Runs before consuming any preview results. A late validation or upload
    /// from the old version must not overwrite the replacement.
    pub(super) fn process_changed_cover_thumbnails(&mut self) {
        for (folder, cover) in self.disk_cache.take_changed_covers() {
            if !self.cache_manager.has_folder_preview_state(&folder) {
                // An evicted texture can still have a validation in flight.
                self.cache_manager
                    .folder_preview_requests
                    .invalidate(&folder);
                self.cache_manager
                    .forget_folder_preview_request_cooldown(&folder);
                self.scanned_folders.pop(&folder);
                continue;
            }
            let listing = self.folder_preview_listing(&folder);
            if matches!(listing.cover, Some(Some(path)) if path != cover) {
                continue;
            }
            let relevant = listing.relevant;
            let missing_hint = listing.cover == Some(None);

            self.suppress_next_folder_preview_invalidation
                .remove(&folder);
            if !self.cache_manager.has_folder_preview(&folder)
                || !self.show_folder_previews
                || !relevant
                || missing_hint
            {
                // A listing without a cover hint cannot request a refresh.
                // Let its next visible slot rediscover the cover; otherwise
                // the old full-size texture would suppress loading indefinitely.
                if missing_hint {
                    self.scanned_folders.pop(&folder);
                }
                self.cache_manager.invalidate_folder_preview(&folder);
                continue;
            }

            self.request_folder_preview_refresh_preserving_current(folder.clone());
            // This refresh has no associated cover resolver result to consume it.
            self.suppress_next_folder_preview_invalidation
                .remove(&folder);
        }
    }
}
