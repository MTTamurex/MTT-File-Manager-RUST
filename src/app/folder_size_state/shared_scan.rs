//! A list scan can become the panel's source after the worker has started it.
use super::{FolderSizeState, FOLDER_SIZE_REQUEST_TIMEOUT};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Default)]
pub struct BatchJob {
    claimed: Arc<AtomicBool>,
    pub(crate) cancel: Arc<AtomicBool>,
}

impl BatchJob {
    pub(crate) fn try_claim(&self) -> bool {
        !self.claimed.swap(true, Ordering::AcqRel)
    }

    /// The group lookup ended without an answer. Until the individual retry
    /// starts, the panel can take this job just like any other queued row.
    pub(crate) fn release_for_retry(&self) {
        self.claimed.store(false, Ordering::Release);
    }
}

#[derive(Default)]
pub struct BatchClaim {
    pub(super) job: BatchJob,
    pub(super) panel_deadline: Option<Instant>,
    pub(super) timed_out: bool,
}

impl FolderSizeState {
    pub(super) fn batch_scan_started(&self, path: &PathBuf) -> bool {
        self.is_batch_request_in_flight(path)
            && self
                .batch_claims
                .get(path)
                .is_none_or(|claim| claim.job.claimed.load(Ordering::Acquire))
    }

    pub(super) fn await_shared_scan(&mut self, path: &PathBuf, now: Instant) {
        if let Some(claim) = self.batch_claims.get_mut(path) {
            if !claim.timed_out {
                claim
                    .panel_deadline
                    .get_or_insert(now + FOLDER_SIZE_REQUEST_TIMEOUT);
            }
        }
    }

    /// Drain completed batch results before applying the deadline. Keep the
    /// claim until acknowledgement so late messages cannot affect a retry.
    pub(crate) fn expire_shared_scans(&mut self, now: Instant) -> bool {
        let mut expired = Vec::new();
        for (path, claim) in &mut self.batch_claims {
            if claim.panel_deadline.is_some_and(|deadline| deadline <= now) {
                claim.panel_deadline = None;
                claim.timed_out = true;
                claim.job.cancel.store(true, Ordering::Release);
                expired.push(path.clone());
            }
        }
        for path in &expired {
            self.batch_progress.remove(path);
            self.selection_size.failed(path);
            self.record_failure(path.clone(), now);
        }
        !expired.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::folder_size_state::{
        tests::test_state, BatchSizeResult, FolderContentSummary, FOLDER_SIZE_FAILURE_RETRY_DELAY,
    };
    use std::sync::mpsc;
    use std::time::Duration;

    fn running() -> (FolderSizeState, BatchJob, BatchSizeResult) {
        let mut state = test_state();
        let (tx, rx) = mpsc::channel();
        state.batch_req_sender = tx;
        assert!(state.enqueue_batch_size(PathBuf::from("folder")).unwrap());
        let (folder_path, request_generation, request_epoch, job) = rx.recv().unwrap();
        assert!(job.try_claim());
        let result = BatchSizeResult {
            folder_path,
            request_generation,
            request_epoch,
            complete: false,
            cancelled: false,
            service_failure: false,
            summary: Some(FolderContentSummary::size_only(25)),
        };
        (state, job, result)
    }

    #[test]
    fn partial_display_arms_once_and_never_replaces_confirmed_counts() {
        let (mut state, _, mut result) = running();
        let path = &result.folder_path;
        assert!(!state.finish_batch_result(&result));
        assert_eq!(state.summary_for_panel_render(path), (result.summary, true));
        let now = Instant::now();
        let timeout = state.next_request_timeout(now).unwrap();
        assert!(timeout <= FOLDER_SIZE_REQUEST_TIMEOUT);
        assert!(state.export_size_snapshot().is_empty());
        assert!(state.panel_stale_cache.is_empty());
        result.summary = Some(FolderContentSummary::size_only(50));
        assert!(!state.finish_batch_result(&result));
        assert_eq!(state.summary_for_panel_render(path), (result.summary, true));
        assert_eq!(state.next_request_timeout(now), Some(timeout));
        let prior = FolderContentSummary::complete(100, 2, 1);
        state.cache_completed_panel_summary(path.clone(), prior);
        assert_eq!(state.summary_for_panel_render(path), (Some(prior), false));
    }

    #[test]
    fn timeout_only_cancels_shared_job_and_rejects_late_progress_and_completion() {
        let (mut state, job, mut result) = running();
        let (tx, rx) = mpsc::channel();
        state.req_sender = tx;
        let (batch_tx, batch_rx) = mpsc::channel();
        state.batch_req_sender = batch_tx;
        state.enqueue_batch_size(PathBuf::from("other")).unwrap();
        let other = batch_rx.recv().unwrap().3;
        let path = result.folder_path.clone();
        let now = Instant::now();
        let due = now + FOLDER_SIZE_REQUEST_TIMEOUT;
        assert!(!state.request_panel_refresh(path.clone(), now));
        assert!(!state.request_panel_refresh(path.clone(), now + Duration::from_secs(10)));
        assert!(!state.finish_batch_result(&result));
        assert!(!state.expire_shared_scans(due - Duration::from_millis(1)));
        assert!(state.expire_shared_scans(due));
        assert!(job.cancel.load(Ordering::Acquire));
        assert!(!other.cancel.load(Ordering::Acquire));
        assert!(state.is_failure_shown(&path, due));
        assert_eq!(state.next_request_timeout(due), None);
        assert!(!state.finish_batch_result(&result));
        assert_eq!(state.summary_for_panel_render(&path), (None, false));
        assert!(state.request_panel_refresh(path.clone(), due + FOLDER_SIZE_FAILURE_RETRY_DELAY));
        let retry = rx.try_recv().unwrap();
        result.complete = true;
        result.summary = Some(FolderContentSummary::complete(25, 1, 0));
        assert!(!state.finish_batch_result(&result));
        assert!(!state.batch_loading.contains(&path));
        assert!(state.is_active_request(&path, retry.request_id));
        assert!(state.panel_stale_cache.is_empty());
        assert!(!state.batch_cache.contains(&path));
    }

    #[test]
    fn navigation_cancels_the_job_and_forgets_its_deadline() {
        let (mut state, job, result) = running();
        let now = Instant::now();
        state.request_panel_refresh(result.folder_path.clone(), now);
        state.cancel_batch();
        assert!(job.cancel.load(Ordering::Acquire));
        assert_eq!(state.next_request_timeout(now), None);
        assert!(!state.expire_shared_scans(now + FOLDER_SIZE_REQUEST_TIMEOUT));
        assert!(!state.is_failure_shown(&result.folder_path, now));
    }
}
