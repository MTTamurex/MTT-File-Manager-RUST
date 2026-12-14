//! Confirmed details-panel summaries and bounded, silent revalidation.
use super::*;

impl FolderSizeState {
    pub fn cache_completed_panel_summary(&mut self, path: PathBuf, summary: FolderContentSummary) {
        if summary.has_counts() {
            self.panel_stale_cache.put(path.clone(), summary);
            self.panel_deferred_revalidation.remove(&path);
            self.prune_panel_revalidations_without_stale();
        }
    }

    pub fn reschedule_panel_revalidation_if_stale(&mut self, path: &PathBuf, now: Instant) {
        if self.panel_stale_cache.contains(path) {
            // Repeated changes must not keep pushing the deadline forward.
            self.panel_deferred_revalidation
                .entry(path.clone())
                .or_insert(now + PANEL_STALE_REVALIDATION_DELAY);
        }
    }

    /// The journal settling period already elapsed. Do not add a second
    /// three-second wait if the preview arrived during that period.
    pub fn release_panel_revalidation(&mut self, path: &PathBuf, now: Instant) {
        if self.panel_stale_cache.contains(path) {
            self.panel_deferred_revalidation.insert(path.clone(), now);
        }
    }

    /// Called for the actual folder on screen, including the auto-hide overlay.
    /// A panel snapshot can outlive either LRU required by settled_probe_paths.
    pub fn refresh_visible_panel(&mut self, path: &PathBuf, now: Instant, busy: bool) {
        if !self.panel_stale_cache.contains(path) || self.loading.contains(path) {
            return;
        }
        if !self.panel_deferred_revalidation.contains_key(path)
            && !self.pending_revalidation.contains_key(path)
            && (!self.batch_cache.contains(path) || !self.display_size_cache.contains(path))
        {
            self.trace_invalidation(path, "monitor_evicted");
            self.release_panel_revalidation(path, now);
        }
        if !busy {
            if self
                .panel_deferred_revalidation
                .get(path)
                .is_some_and(|due| *due <= now)
                && self.batch_scan_started(path)
            {
                self.await_shared_scan(path, now);
                return;
            }
            if let Some(target) = self.take_due_panel_revalidation(now, path) {
                self.request_panel_refresh(target, now);
            }
        }
    }

    pub fn summary_for_panel_render(
        &mut self,
        path: &PathBuf,
    ) -> (Option<FolderContentSummary>, bool) {
        if let Some(summary) = self.panel_stale_cache.get(path).copied() {
            // Display only: request scheduling uses the real loading/pending state.
            // Neither progress nor a size-only result replaces a confirmed triplet.
            return (Some(summary), false);
        }
        let summary = self.cache.peek(path).copied();
        let loading = self.loading.contains(path);
        if !loading {
            if let Some(complete) = summary.filter(|s| s.has_counts()) {
                self.cache_completed_panel_summary(path.clone(), complete);
            } else if let Some(size) = self.batch_progress.get(path).copied() {
                // Progress is display-only and suppresses the normal request
                // action, so arm the shared timeout here as well.
                self.await_shared_scan(path, Instant::now());
                return (Some(FolderContentSummary::size_only(size)), true);
            }
        }
        (summary, loading)
    }

    pub fn take_due_panel_revalidation(&mut self, now: Instant, path: &PathBuf) -> Option<PathBuf> {
        let deadline = self.panel_deferred_revalidation.get(path).copied()?;
        if self.delete_activity.affects(path)
            || deadline > now
            || self.loading.contains(path)
            || self.batch_scan_started(path)
            || self.pending_revalidation.contains_key(path)
            || self.is_failure_active(path, now)
        {
            return None;
        }
        self.panel_deferred_revalidation.remove(path);
        self.panel_stale_cache.contains(path).then(|| path.clone())
    }

    /// All automatic details-panel requests share deduplication, debounce and
    /// failure backoff. Deferring a request must not cancel another active scan.
    pub fn request_panel_refresh(&mut self, path: PathBuf, now: Instant) -> bool {
        if let Some(reason) = self.panel_refresh_block(&path, now) {
            self.panel_wait_trace.note_block(&path, reason);
            return false;
        }
        if !self.claim_panel_work(&path) {
            self.await_shared_scan(&path, now);
            self.panel_wait_trace.note_block(&path, "batch_in_flight");
            // A cancelled or invalidated batch might not supply a new summary.
            self.release_panel_revalidation(&path, now);
            return false;
        }
        let epoch = self
            .batch_invalidation_epoch
            .get(&path)
            .copied()
            .unwrap_or(0);
        self.cancel.store(true, Ordering::Release);
        let sent = self.dispatch_request(path.clone(), epoch, now);
        if sent {
            self.panel_wait_trace.note_request(&path);
        }
        sent
    }

    /// Why the panel may not ask for `path` now, as a diagnostics label.
    fn panel_refresh_block(&mut self, path: &PathBuf, now: Instant) -> Option<&'static str> {
        if !crate::infrastructure::folder_size_policy::sizes_available(path) {
            Some("sizes_unavailable")
        } else if self.delete_activity.affects(path) {
            Some("delete_activity")
        } else if self.loading.contains(path) {
            Some("in_flight")
        } else if self.awaits_revalidation(path) && !self.can_preview_index(path, now) {
            Some("awaits_revalidation")
        } else if self
            .panel_deferred_revalidation
            .get(path)
            .is_some_and(|due| *due > now)
        {
            Some("deferred_revalidation")
        } else if self.is_failure_active(path, now) {
            Some(if self.service_failures.contains(path) {
                "service_retry"
            } else {
                "failure_backoff"
            })
        } else {
            None
        }
    }

    fn prune_panel_revalidations_without_stale(&mut self) {
        let cache = &self.panel_stale_cache;
        self.panel_deferred_revalidation
            .retain(|path, _| cache.contains(path));
    }
}

#[cfg(test)]
mod tests;
