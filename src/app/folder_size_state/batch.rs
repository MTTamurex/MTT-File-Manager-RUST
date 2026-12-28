use super::{BatchSizeRequest, BatchSizeResult, FolderSizeState};
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

pub(super) const MAX_REQUESTS_PER_UPDATE: usize = 30;
pub(super) const MAX_IN_FLIGHT_REQUESTS: usize = 120;
/// Longer than a full batch queue takes under a busy service (120 requests,
/// each retrying for up to 2 s), yet half the probe window, so a result never
/// comes back already too old to verify. Only an older leftover is dropped.
const MAX_REQUEST_AGE: std::time::Duration = std::time::Duration::from_secs(300);

impl FolderSizeState {
    /// Completed values only: display caches can also contain in-flight totals.
    pub(crate) fn export_size_snapshot(&self) -> std::collections::HashMap<String, u64> {
        use crate::domain::file_tag::normalize_tag_path_key;
        let now = std::time::Instant::now();
        let unavailable: std::collections::HashSet<_> = self
            .loading
            .iter()
            .chain(
                self.failed_until
                    .iter()
                    .filter(|(_, until)| **until > now)
                    .map(|(path, _)| path),
            )
            .map(|path| normalize_tag_path_key(path))
            .collect();
        let mut sizes: std::collections::HashMap<_, _> = self
            .size_sorting
            .current_sizes()
            .map(|(path, size)| (normalize_tag_path_key(path), *size))
            .collect();
        for (path, size) in self.batch_cache.iter() {
            let key = normalize_tag_path_key(path);
            if !unavailable.contains(&key) {
                sizes.entry(key).or_insert(*size);
            }
        }
        for (path, summary) in self.cache.iter() {
            let key = normalize_tag_path_key(path);
            if !unavailable.contains(&key) {
                sizes.entry(key).or_insert(summary.total_size);
            }
        }
        for path in self.pending_revalidation.keys() {
            sizes.remove(&normalize_tag_path_key(path));
        }
        // Sizes cached before a drive lost folder sizes must not be exported.
        if crate::infrastructure::folder_size_policy::unavailable_mask() != 0 {
            sizes.retain(|key, _| {
                crate::infrastructure::folder_size_policy::sizes_available(std::path::Path::new(
                    key,
                ))
            });
        }
        sizes
    }

    pub fn fail_batch_requests(&mut self) -> bool {
        let had_pending = !self.batch_loading.is_empty();
        self.batch_loading.clear();
        self.batch_progress.clear();
        self.batch_request_epochs.clear();
        self.batch_claims.clear();
        let sorting_changed = self.size_sorting.mark_worker_disconnected();
        let selection_changed = self.selection_size.mark_worker_disconnected();
        had_pending || sorting_changed || selection_changed
    }

    pub fn cache_completed_folder_size(&mut self, path: PathBuf, size: u64) {
        let now = std::time::Instant::now();
        // A change between the request and this result may be missing from
        // it: probes must still look for changes since the request. A start
        // older than any live request is a leftover and is not trusted.
        let requested = self
            .size_request_started
            .remove(&path)
            .filter(|started| now.saturating_duration_since(*started) <= MAX_REQUEST_AGE)
            .unwrap_or(now);
        let background_refreshed_at = self
            .display_size_cache
            .peek(&path)
            .and_then(|value| value.background_refreshed_at);
        self.display_size_cache.put(
            path.clone(),
            super::DisplayFolderSize {
                size,
                checked_at: requested,
                background_refreshed_at,
            },
        );
        self.batch_progress.remove(&path);
        self.batch_cache.put(path.clone(), size);
        self.size_sorting.complete(&path, size);
        self.selection_size.complete(&path, size);
    }

    pub fn invalidate_calculated_folder_size(&mut self, path: &Path) {
        self.batch_progress.remove(path);
        self.batch_cache.pop(path);
        self.size_sorting.invalidate(path);
        self.selection_size.invalidate(path);
    }

    /// Each visible view gets the same budget. A deferred or duplicate request
    /// must not starve later rows that are ready for a refresh.
    pub(crate) fn enqueue_visible_sizes(&mut self, paths: Vec<PathBuf>) {
        let mut sent = 0;
        for path in paths {
            match self.enqueue_batch_size(path) {
                Ok(true) => sent += 1,
                Ok(false) => continue,
                Err(_) => break,
            }
            if sent >= MAX_REQUESTS_PER_UPDATE {
                break;
            }
        }
    }

    /// Returns false when already pending or temporarily deferred/capacity-limited.
    pub fn enqueue_batch_size(
        &mut self,
        path: PathBuf,
    ) -> Result<bool, std::sync::mpsc::SendError<BatchSizeRequest>> {
        // All producers share the same bound. Deferred revalidation keeps its
        // first deadline, so continuous notifications cannot postpone retries.
        if !crate::infrastructure::folder_size_policy::sizes_available(&path)
            || self.delete_activity.affects(&path)
            || self.batch_loading.contains(&path)
            || self.loading.contains(&path)
            || self.pending_revalidation.contains_key(&path)
            || self.batch_loading.len() >= MAX_IN_FLIGHT_REQUESTS
        {
            return Ok(false);
        }
        let generation = self.batch_generation.load(Ordering::Acquire);
        let epoch = self
            .batch_invalidation_epoch
            .get(&path)
            .copied()
            .unwrap_or(0);
        let claim = super::BatchClaim::default();
        self.batch_req_sender
            .send((path.clone(), generation, epoch, claim.job.clone()))?;
        self.batch_claims.insert(path.clone(), claim);
        self.size_request_started
            .insert(path.clone(), std::time::Instant::now());
        self.batch_loading.insert(path.clone());
        self.batch_request_epochs.insert(path, epoch);
        Ok(true)
    }

    /// A running batch publishes its result to both consumers. If still queued,
    /// transfer ownership to the panel so it need not wait behind unrelated scans.
    pub(super) fn claim_panel_work(&mut self, path: &PathBuf) -> bool {
        if !self.is_batch_request_in_flight(path) {
            return true;
        }
        let Some(claimed) = self.batch_claims.get(path) else {
            return false;
        };
        if !claimed.job.try_claim() {
            return false;
        }
        self.batch_claims.remove(path);
        self.batch_loading.remove(path);
        self.batch_request_epochs.remove(path);
        true
    }

    /// Apply display-only progress or publish a validated terminal snapshot.
    /// Returns true only for a current terminal result.
    /// A previous navigation must not release a newer request for the same path.
    pub fn finish_batch_result(&mut self, result: &BatchSizeResult) -> bool {
        if result.request_generation != self.batch_generation.load(Ordering::Acquire) {
            return false;
        }
        if self
            .batch_request_epochs
            .get(&result.folder_path)
            .is_some_and(|epoch| result.request_epoch < *epoch)
        {
            return false;
        }
        if !result.complete {
            if self.delete_activity.affects(&result.folder_path)
                || !self.is_batch_request_in_flight(&result.folder_path)
            {
                return false;
            }
            if !self.loading.contains(&result.folder_path)
                && self.batch_request_epochs.get(&result.folder_path) == Some(&result.request_epoch)
                && result.request_epoch
                    >= self
                        .batch_invalidation_epoch
                        .get(&result.folder_path)
                        .copied()
                        .unwrap_or(0)
            {
                if let Some(summary) = result.summary {
                    let partial = self
                        .batch_progress
                        .entry(result.folder_path.clone())
                        .or_default();
                    *partial = (*partial).max(summary.total_size);
                }
            }
            return false;
        }
        self.batch_progress.remove(&result.folder_path);
        self.batch_loading.remove(&result.folder_path);
        self.batch_request_epochs.remove(&result.folder_path);
        if self
            .batch_claims
            .remove(&result.folder_path)
            .is_some_and(|claim| claim.timed_out)
        {
            return false;
        }
        if result.cancelled || self.delete_activity.affects(&result.folder_path) {
            self.invalidate_calculated_folder_size(&result.folder_path);
            return false;
        }
        if result.request_epoch
            < self
                .batch_invalidation_epoch
                .get(&result.folder_path)
                .copied()
                .unwrap_or(0)
        {
            return false;
        }
        if let Some(summary) = result.summary {
            // Publish one snapshot only after generation/epoch validation. Never
            // combine new sizes with counts from a different snapshot.
            self.cache_completed_folder_size(result.folder_path.clone(), summary.total_size);
            // Only refresh existing panel entries. Unseen rows must not evict
            // folders the user actually inspected.
            if summary.has_counts() {
                if let Some(previous) = self.panel_stale_cache.peek_mut(&result.folder_path) {
                    *previous = summary;
                    self.panel_wait_trace
                        .note_result(&result.folder_path, 0, false);
                    self.panel_deferred_revalidation.remove(&result.folder_path);
                }
            }
            self.clear_failure(&result.folder_path);
            self.cache.put(result.folder_path.clone(), summary);
        }
        true
    }
}
