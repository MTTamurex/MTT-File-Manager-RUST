//! Stopping pending preview work when its Appearance switch is turned off.
//! Requests a worker has already claimed may still finish.

use crate::app::state::ImageViewerApp;
use std::sync::atomic::Ordering;

impl ImageViewerApp {
    /// Drops queued thumbnail work, including a running bulk scan.
    pub(crate) fn stop_thumbnail_work(&mut self) {
        // A finished walk clears the scanning flag while its requests are
        // still queued, and `clear_pending` keeps bulk requests.
        let bulk_outstanding = self.bulk_thumbnail_scanning.load(Ordering::Relaxed)
            || self.bulk_thumbnail_total.load(Ordering::Relaxed)
                > self.bulk_thumbnail_completed.load(Ordering::Relaxed);
        if bulk_outstanding {
            let session = self.bulk_thumbnail_session.load(Ordering::Relaxed);
            self.cancel_bulk_thumbnail_scan(session);
        }
        let removed = self.thumbnail_queue.clear_pending();
        // Finished results would only become textures nobody draws.
        let mut drained = 0usize;
        while self.image_receiver.try_recv().is_ok() {
            drained += 1;
        }
        self.pending_thumbnails.clear();
        // No result will arrive for the dropped requests; without this the
        // same paths would be throttled when the switch is turned back on.
        self.cache_manager.forget_thumbnail_requests();
        log::info!(
            "Thumbnails switched off: queued_removed={} results_dropped={}",
            removed,
            drained
        );
    }

    /// Cancels queued and claimed folder previews before they are stored.
    pub(crate) fn stop_folder_preview_work(&mut self) {
        // Workers skip requests and drop results whose token was invalidated.
        self.cache_manager.folder_preview_requests.invalidate_all();
        self.cache_manager.clear_folder_preview_inflight_state();
        self.pending_folder_preview_replace.clear();
        self.suppress_next_folder_preview_invalidation.clear();
    }

    pub(crate) fn cancel_bulk_thumbnail_scan(&mut self, session: u64) {
        self.bulk_thumbnail_scanning.store(false, Ordering::Relaxed);
        self.bulk_thumbnail_session.fetch_add(1, Ordering::Relaxed);
        let removed = self.thumbnail_queue.cancel_bulk_scan_session(session);
        self.bulk_thumbnail_total.store(0, Ordering::Relaxed);
        self.bulk_thumbnail_completed.store(0, Ordering::Relaxed);
        crate::workers::thumbnail::clear_bulk_thumbnail_progress_for_session(
            &self.bulk_thumbnail_progress,
            session,
        );
        self.bulk_thumbnail_was_scanning = false;
        log::info!(
            "Bulk thumbnail scan cancelled: session={} queued_removed={}",
            session,
            removed
        );
    }
}
