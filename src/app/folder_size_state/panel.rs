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

    pub fn summary_for_panel_render(&self, path: &PathBuf) -> (Option<FolderContentSummary>, bool) {
        if let Some(summary) = self.panel_stale_cache.peek(path).copied() {
            // Display only: request scheduling uses the real loading/pending state.
            // Neither progress nor a size-only result replaces a confirmed triplet.
            return (Some(summary), false);
        }
        (self.cache.peek(path).copied(), self.loading.contains(path))
    }

    pub fn take_due_panel_revalidation(&mut self, now: Instant, path: &PathBuf) -> Option<PathBuf> {
        let deadline = self.panel_deferred_revalidation.get(path).copied()?;
        if self.delete_activity.affects(path)
            || deadline > now
            || self.loading.contains(path)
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
        } else if self.awaits_revalidation(path) {
            // A folder the list parked after a failed query is not waiting
            // for fresher data: the panel asks for it itself.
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
