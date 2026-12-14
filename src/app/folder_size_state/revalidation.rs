use super::FolderSizeState;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

const FOLDER_SIZE_REVALIDATION_INITIAL_DELAY: Duration = super::PANEL_STALE_REVALIDATION_DELAY;
/// Longest wait between retries of a folder whose size query keeps failing.
const FAILED_BATCH_RETRY_MAX_DELAY: Duration = Duration::from_secs(60);
/// Longest wait between retries of a folder the service could not answer
/// right now. While it still cannot, the batch worker fails such retries
/// without asking it, so they are cheap; a longer wait would only delay the
/// sizes once it answers again.
const SERVICE_FAILURE_RETRY_MAX_DELAY: Duration = Duration::from_secs(10);

/// Retry delay after the `failures`-th consecutive failure: 3 s, doubling up
/// to a minute, or to 10 s when the service could not answer. Parked folders
/// are not "in flight", so they do not hold back the working-set trim.
fn failed_batch_retry_delay(failures: u32, service_failure: bool) -> Duration {
    let doublings = failures.saturating_sub(1).min(5);
    let max_delay = if service_failure {
        SERVICE_FAILURE_RETRY_MAX_DELAY
    } else {
        FAILED_BATCH_RETRY_MAX_DELAY
    };
    (FOLDER_SIZE_REVALIDATION_INITIAL_DELAY * (1 << doublings)).min(max_delay)
}

/// The drive or UNC share a path lives on, case-insensitively.
pub(crate) fn volume_root(path: &Path) -> Option<String> {
    match path.components().next()? {
        Component::Prefix(prefix) => {
            Some(prefix.as_os_str().to_string_lossy().to_ascii_lowercase())
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PendingFolderSizeRevalidation {
    deadline: Instant,
    preview_requested: bool,
    release_batch_loading: bool,
    /// Parked after a service-state failure: retried early once the volume
    /// answers again. Folder refusals keep their backoff.
    service_failure: bool,
}

impl FolderSizeState {
    pub fn should_prune_pending_revalidations(&self, now: Instant) -> bool {
        self.pending_revalidation_next_deadline
            .is_some_and(|deadline| deadline <= now)
    }

    pub fn schedule_revalidation(&mut self, folder_path: PathBuf, now: Instant) -> Duration {
        self.schedule_revalidation_after(folder_path, now, FOLDER_SIZE_REVALIDATION_INITIAL_DELAY)
    }

    fn schedule_revalidation_after(
        &mut self,
        folder_path: PathBuf,
        now: Instant,
        delay: Duration,
    ) -> Duration {
        // Keep the first deadline and any failed-request release flag. Watcher
        // events must not postpone the retry or strand a path in batch_loading.
        let deadline = self
            .pending_revalidation
            .entry(folder_path)
            .or_insert(PendingFolderSizeRevalidation {
                deadline: now + delay,
                preview_requested: false,
                release_batch_loading: false,
                service_failure: false,
            })
            .deadline;
        self.pending_revalidation_next_deadline = Some(
            self.pending_revalidation_next_deadline
                .map_or(deadline, |current| current.min(deadline)),
        );
        deadline.saturating_duration_since(now)
    }

    /// Parks a folder whose batch query failed until its retry. Consecutive
    /// failures of the same folder wait longer (see `failed_batch_retry_delay`).
    pub fn schedule_revalidation_if_absent(
        &mut self,
        folder_path: PathBuf,
        now: Instant,
        service_failure: bool,
    ) -> Duration {
        let failures = self
            .batch_failure_attempts
            .entry(folder_path.clone())
            .or_insert(0);
        *failures = failures.saturating_add(1);
        let retry_delay = failed_batch_retry_delay(*failures, service_failure);
        let delay = self.schedule_revalidation_after(folder_path.clone(), now, retry_delay);
        let revalidation = self.pending_revalidation.get_mut(&folder_path).unwrap();
        revalidation.release_batch_loading = true;
        revalidation.service_failure = service_failure;
        delay
    }

    /// A revalidation is scheduled for the folder that is not only the retry
    /// of a failed batch query: its value may still be stale.
    pub fn awaits_revalidation(&self, folder_path: &PathBuf) -> bool {
        self.pending_revalidation
            .get(folder_path)
            .is_some_and(|revalidation| !revalidation.release_batch_loading)
    }

    /// At most one speculative index lookup per settling window. The worker
    /// verifies the filesystem, never probing a drive on the UI thread.
    pub(super) fn can_preview_index(&self, path: &PathBuf, now: Instant) -> bool {
        use crate::infrastructure::indexing_drives;
        self.pending_revalidation.get(path).is_some_and(|entry| {
            !entry.release_batch_loading && !entry.preview_requested && entry.deadline > now
        }) && !self.panel_stale_cache.contains(path)
            && crate::infrastructure::windows::extract_drive_letter(path).is_some()
            && !indexing_drives::is_disabled_for_path(path)
            && !indexing_drives::is_reindexing_for_path(path)
    }

    pub(super) fn reserve_index_preview(&mut self, path: &PathBuf) -> Option<Instant> {
        let entry = self.pending_revalidation.get_mut(path)?;
        if entry.release_batch_loading {
            return None;
        }
        entry.preview_requested = true;
        Some(entry.deadline)
    }

    /// Active requests can outlive the selection or the panel itself.
    pub fn next_request_timeout(&self, now: Instant) -> Option<Duration> {
        self.active_requests
            .values()
            .map(|request| request.deadline)
            .chain(
                self.batch_claims
                    .values()
                    .filter_map(|claim| claim.panel_deadline),
            )
            .map(|deadline| deadline.saturating_duration_since(now))
            .min()
    }

    /// Re-arm on every render: a nearer repaint can supersede a previously
    /// requested timer. Only retry overdue work while it is actually blocked.
    pub fn panel_wake_delay(&self, path: &PathBuf, now: Instant) -> Option<Duration> {
        let pending = self
            .pending_revalidation
            .get(path)
            .map(|entry| entry.deadline);
        let deferred = self
            .panel_deferred_revalidation
            .get(path)
            .copied()
            .filter(|_| !self.batch_scan_started(path));
        let retry = self.failed_until.get(path).copied();
        let deadline = pending.or(deferred.max(retry))?;
        Some(if deadline > now {
            deadline - now
        } else {
            Duration::from_millis(100)
        })
    }

    /// A completed size ends the failure streak of that folder.
    pub fn clear_batch_failure(&mut self, folder_path: &PathBuf) {
        self.batch_failure_attempts.remove(folder_path);
    }

    /// A completed size shows the service answers again for that volume (a
    /// busy period ended), so folders of the same volume parked after a
    /// service-state failure retry now instead of waiting out a backoff of up
    /// to a minute. Folders the service refused (access denied) keep theirs.
    /// Their failure counts are kept: a renewed failure still backs off.
    /// Returns whether any retry was brought forward.
    pub fn retry_parked_failures_on_volume(&mut self, succeeded: &Path, now: Instant) -> bool {
        let volume = volume_root(succeeded);
        if volume.is_none() {
            return false;
        }
        let mut released = false;
        for (path, revalidation) in &mut self.pending_revalidation {
            if revalidation.release_batch_loading
                && revalidation.service_failure
                && revalidation.deadline > now
                && volume_root(path) == volume
            {
                revalidation.deadline = now;
                released = true;
            }
        }
        if released {
            self.pending_revalidation_next_deadline = Some(now);
        }
        released
    }

    /// Batch queries actually running. Folders parked after a failure stay in
    /// `batch_loading` (so the UI keeps their placeholder and they are not
    /// re-requested every frame) but do no work, so they must not hold back
    /// work-sensitive maintenance such as the working-set trim.
    pub fn has_in_flight_batch_requests(&self) -> bool {
        self.batch_loading
            .iter()
            .any(|path| self.is_batch_request_in_flight(path))
    }

    /// A batch query for the folder is running, not parked after a failure.
    pub(crate) fn is_batch_request_in_flight(&self, folder_path: &PathBuf) -> bool {
        self.batch_loading.contains(folder_path)
            && !self
                .batch_claims
                .get(folder_path)
                .is_some_and(|claim| claim.timed_out)
            && !self
                .pending_revalidation
                .get(folder_path)
                .is_some_and(|revalidation| revalidation.release_batch_loading)
    }

    pub fn cancel_revalidation(&mut self, folder_path: &PathBuf) {
        if self.pending_revalidation.remove(folder_path).is_some()
            && self.pending_revalidation.is_empty()
        {
            self.pending_revalidation_next_deadline = None;
        }
    }

    pub fn cancel_revalidations(&mut self, folder_paths: &[PathBuf]) {
        for path in folder_paths {
            self.cancel_revalidation(path);
        }
    }

    pub fn take_expired_revalidations(&mut self, now: Instant) -> Vec<(PathBuf, bool)> {
        let mut expired = Vec::new();
        self.pending_revalidation.retain(|path, revalidation| {
            let keep = revalidation.deadline > now;
            if !keep {
                if !revalidation.release_batch_loading {
                    super::panel_wait_trace::log_revalidation(
                        path,
                        revalidation.deadline,
                        now,
                        self.panel_stale_cache.contains(path),
                        revalidation.preview_requested,
                    );
                }
                expired.push((path.clone(), revalidation.release_batch_loading));
            }
            keep
        });
        self.pending_revalidation_next_deadline = self
            .pending_revalidation
            .values()
            .map(|entry| entry.deadline)
            .min();
        expired
    }
}
