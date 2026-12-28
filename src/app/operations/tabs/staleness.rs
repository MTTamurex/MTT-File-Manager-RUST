use super::tab_listing_path;
use crate::app::state::ImageViewerApp;
use std::path::Path;
use std::time::Instant;

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq)]
enum ListingCheck {
    Reload,
    Reuse,
    Probe,
}

fn check_listing(
    current_version: Option<u64>,
    pending_version: Option<u64>,
    probe_cache: bool,
    transfer_cooldown: bool,
) -> ListingCheck {
    // The stream ends before SQLite publication acknowledges the dirty marker.
    // Only the pending projection of that very scan already covers the change.
    if let Some(version) = current_version {
        return if pending_version == Some(version) {
            ListingCheck::Reuse
        } else {
            ListingCheck::Reload
        };
    }
    // A recent-change probe would also report the transfer itself. A later
    // invalidation always wins above, even during the watcher's cooldown.
    if !probe_cache || (pending_version.is_some() && transfer_cooldown) {
        ListingCheck::Reuse
    } else {
        ListingCheck::Probe
    }
}

impl ImageViewerApp {
    pub(crate) fn tab_path_staleness(
        &self,
        path: &Path,
        pending_version: Option<u64>,
        probe_cache: bool,
    ) -> (bool, bool, bool) {
        // Focus supplies a navigation path; tabs that also invalidate storage
        // can pass their already resolved listing path, which stays borrowed.
        let listing = tab_listing_path(path);
        let path = listing.as_ref();
        match check_listing(
            self.directory_dirty_registry.version(path),
            pending_version,
            probe_cache,
            self.watcher_cooldown_until
                .is_some_and(|until| Instant::now() < until),
        ) {
            ListingCheck::Reload => return (true, true, false),
            ListingCheck::Reuse => return (false, false, false),
            ListingCheck::Probe => {}
        }
        if crate::infrastructure::onedrive::is_cloud_sync_path(path) {
            let is_stale = self
                .directory_cache
                .cached_at_ms(path)
                .map(|cached_at_ms| {
                    !crate::infrastructure::onedrive::directory_cache_is_recent(cached_at_ms)
                })
                .unwrap_or(true);
            return (false, is_stale, false);
        }
        if crate::infrastructure::indexing_drives::is_disabled_for_path(path) {
            // Without an index the service cannot tell whether the folder
            // changed while the tab was inactive, so reload it.
            return (false, true, false);
        }
        if self.global_search.available {
            let path_string = path.to_string_lossy().into_owned();
            return match crate::infrastructure::global_search::check_paths_modified(
                &[path_string],
                120,
            ) {
                Ok(modified) => (false, !modified.is_empty(), true),
                Err(error) => {
                    log::debug!("[TAB] Search service check_paths_modified failed; skipping UI-thread mtime fallback: {}", error);
                    (false, false, false)
                }
            };
        }
        // Watcher and consistency probes handle uncached directories without
        // filesystem metadata calls on the UI thread.
        (false, false, false)
    }
}
