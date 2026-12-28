//! A folder can finish streaming before its visible rows finish sorting.
use super::{FileEntry, PanelSnapshot};
use crate::app::state::ImageViewerApp;
use crate::domain::special_paths::is_virtual_path;
use crate::tabs::TabState;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[cfg(test)]
mod tests;

pub(in crate::app) fn pending_folder_rebuild(path: &str, loading: bool, pending: bool) -> bool {
    pending && !loading && !path.is_empty() && !is_virtual_path(path)
}

// A stream that already delivered its end marker can still be publishing
// the listing to SQLite. Detach from it without cancelling that publication.
fn leave_stream(token: &AtomicUsize, generation: usize, final_rebuild: bool) {
    if !final_rebuild {
        // A saved tab may share a token with a newer live load.
        let _ = token.compare_exchange(
            generation,
            generation.wrapping_add(1),
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
    }
}

// with_inactive_panel swaps the listing and its pending flags, but the
// request id and in-flight bit always belong to the focused panel.
pub(in crate::app) fn retire_focused_request(
    inactive_context: bool,
    request_id: &mut usize,
    in_flight: &mut bool,
) {
    if !inactive_context {
        *request_id = request_id.wrapping_add(1);
        *in_flight = false;
    }
}

fn snapshot_rebuild(
    path: &str,
    loading: bool,
    incomplete: bool,
    inactive_context: bool,
    in_flight: bool,
    pending: (bool, usize),
) -> (bool, usize) {
    let focused_job = !inactive_context && in_flight;
    if !pending_folder_rebuild(path, loading, focused_job || pending.0) {
        return pending;
    }
    // Outer tabs don't store load errors or the deferred-clear flag.
    if incomplete {
        return (false, 0);
    }
    // The request id belongs to the focused view. A saved copy needs its own
    // rebuild after a switch, even if the final batch left zero rows.
    if focused_job {
        (true, usize::MAX)
    } else {
        pending
    }
}

impl ImageViewerApp {
    pub(in crate::app) fn leave_tab_stream(&self) {
        let final_rebuild = pending_folder_rebuild(
            &self.navigation_state.current_path,
            self.is_loading_folder,
            self.snapshot_items_rebuild().0,
        );
        leave_stream(&self.folder_load_generation, self.generation, final_rebuild);
    }

    pub(in crate::app) fn snapshot_items_rebuild(&self) -> (bool, usize) {
        snapshot_rebuild(
            &self.navigation_state.current_path,
            self.is_loading_folder,
            self.pending_all_items_clear || self.folder_load_error.is_some(),
            self.in_inactive_panel_context,
            self.items_rebuild_in_flight,
            (self.pending_items_rebuild, self.pending_items_count),
        )
    }
}

impl PanelSnapshot {
    pub(in crate::app) fn has_pending_folder_rebuild(&self) -> bool {
        !self.pending_all_items_clear
            && self.folder_load_error.is_none()
            && pending_folder_rebuild(
                &self.path,
                self.is_loading_folder,
                self.pending_items_rebuild,
            )
    }

    fn can_rebuild_prefix(&self) -> bool {
        !self.pending_all_items_clear
            && !self.hold_visible_items_until_load_complete
            && !self.all_items.is_empty()
            && self.has_live_read()
    }

    // Submitting a focused sort consumed its pending flag. The focus swap
    // retires that request, but the physical panel keeps receiving batches.
    pub(in crate::app) fn requeue_prefix_on_focus_loss(&mut self, focused_job: bool) {
        if focused_job && !self.pending_items_rebuild && self.can_rebuild_prefix() {
            self.pending_items_rebuild = true;
            self.pending_items_count = self.all_items.len();
        }
    }

    pub(in crate::app) fn resume_prefix_on_focus(&self) -> bool {
        self.pending_items_rebuild && self.can_rebuild_prefix()
    }

    pub(in crate::app) fn keep_rebuild_on_focus(&self, inactive_job: bool) -> bool {
        inactive_job
            || self.inactive_final_items_rebuild_pending
            || self.has_pending_folder_rebuild()
            || self.resume_prefix_on_focus()
    }

    pub(in crate::app) fn pending_listing_version(&self) -> Option<u64> {
        self.listing_dirty_version
            .filter(|_| self.has_pending_folder_rebuild())
    }

    // An initial read can have a pending prefix without a dirty marker.
    fn has_live_read(&self) -> bool {
        self.is_loading_folder
            && self.folder_load_error.is_none()
            && self.generation != 0
            && self.folder_load_generation.load(Ordering::Relaxed) == self.generation
            && !self.path.is_empty()
            && self.loaded_path == self.path
            && !is_virtual_path(&self.path)
    }

    pub(in crate::app) fn live_read_version(&self) -> Option<u64> {
        self.listing_dirty_version.filter(|_| self.has_live_read())
    }

    // Focus keeps the stream attached. Restoring a saved tab must restart partial reads.
    pub(in crate::app) fn listing_version_on_focus(&self) -> Option<u64> {
        self.live_read_version()
            .or_else(|| self.pending_listing_version())
    }

    pub(in crate::app) fn leave_saved_stream(&self) {
        leave_stream(
            &self.folder_load_generation,
            self.generation,
            self.has_pending_folder_rebuild(),
        );
    }

    pub(in crate::app) fn needs_listing_on_restore(&self) -> bool {
        self.is_loading_folder
            || (self.items.is_empty()
                && self.all_items.is_empty()
                && !self.has_pending_folder_rebuild())
    }
}

pub(in crate::app) fn store_tab_listing(
    tab: &mut TabState,
    items: &Arc<Vec<FileEntry>>,
    all_items: &Arc<Vec<FileEntry>>,
    rebuild: (bool, usize),
) {
    (tab.pending_items_rebuild, tab.pending_items_count) = rebuild;
    tab.items = items.clone();
    tab.all_items = all_items.clone();
    tab.items_snapshot_compact = compact(
        &mut tab.items,
        &mut tab.all_items,
        &tab.search_query,
        tab.is_loading_folder,
        tab.pending_items_rebuild,
    );
}

/// Equal lengths only allow compaction once the visible rows are up to date.
pub(super) fn compact(
    items: &mut Arc<Vec<FileEntry>>,
    all_items: &mut Arc<Vec<FileEntry>>,
    query: &str,
    loading: bool,
    pending: bool,
) -> bool {
    if !query.is_empty() || loading || pending || items.len() != all_items.len() {
        return false;
    }
    *all_items = std::mem::take(items);
    true
}
