use crate::ui::cache::FxHashSet;
use lru::LruCache;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

const INVALIDATION_EPOCH_PRUNE_INTERVAL: Duration = Duration::from_secs(2);
const INVALIDATION_EPOCH_PRUNE_THRESHOLD: usize = 1_024;
const FOLDER_SIZE_FAILURE_RETRY_DELAY: Duration = Duration::from_secs(30);
/// Retry delay of a folder the service could not answer right now (busy,
/// preparing, catching up). It is shown as still calculating meanwhile.
const FOLDER_SIZE_SERVICE_RETRY_DELAY: Duration = Duration::from_secs(3);
const FOLDER_SIZE_REQUEST_TIMEOUT: Duration = Duration::from_secs(45);
pub(crate) const PANEL_STALE_REVALIDATION_DELAY: Duration = Duration::from_secs(3);

mod batch;
mod content_probe;
mod panel;
mod panel_wait_trace;
pub use content_probe::{DisplayFolderSize, PendingContentProbe};
pub(crate) use panel_wait_trace::folder_trace_id;
pub use panel_wait_trace::{PanelSizeDisplay, PanelWaitTrace};
mod revalidation;
pub(crate) use revalidation::volume_root;
pub use revalidation::PendingFolderSizeRevalidation;
mod sorting;
pub use sorting::SizeSortingState;
mod selection;
pub use selection::{SelectionSizeState, SelectionSizeSummary};
mod shared_scan;
pub use shared_scan::{BatchClaim, BatchJob};

#[derive(Debug, Clone, Copy)]
pub struct ActiveFolderSizeRequest {
    request_id: u64,
    deadline: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderContentSummary {
    pub total_size: u64,
    pub file_count: Option<u64>,
    pub folder_count: Option<u64>,
}

impl FolderContentSummary {
    pub fn size_only(total_size: u64) -> Self {
        Self {
            total_size,
            file_count: None,
            folder_count: None,
        }
    }

    pub fn complete(total_size: u64, file_count: u64, folder_count: u64) -> Self {
        Self {
            total_size,
            file_count: Some(file_count),
            folder_count: Some(folder_count),
        }
    }

    pub fn has_counts(&self) -> bool {
        self.file_count.is_some() && self.folder_count.is_some()
    }

    pub fn with_total_size(self, total_size: u64) -> Self {
        Self { total_size, ..self }
    }
}

#[derive(Debug, Clone)]
pub enum FolderSizeMessage {
    Progress {
        folder_path: PathBuf,
        summary: FolderContentSummary,
        request_epoch: u64,
        request_id: u64,
    },
    Complete {
        folder_path: PathBuf,
        summary: FolderContentSummary,
        request_epoch: u64,
        request_id: u64,
    },
    Cancelled {
        folder_path: PathBuf,
        request_epoch: u64,
        request_id: u64,
    },
    Failed {
        folder_path: PathBuf,
        request_epoch: u64,
        request_id: u64,
        /// The service could not answer right now but is expected to within
        /// seconds: shown as still calculating and asked again soon.
        retry_soon: bool,
    },
}

#[derive(Debug)]
pub struct FolderSizeRequest {
    pub folder_path: PathBuf,
    pub request_epoch: u64,
    pub request_id: u64,
    pub preview_deadline: Option<Instant>,
    pub queued_at: Instant,
}

/// Result from the batch folder-size worker.
///
/// Carries the `request_epoch` that was active when the request was sent,
/// allowing the consumer to detect stale results from scans that started
/// before a cache invalidation.
pub struct BatchSizeResult {
    pub folder_path: PathBuf,
    /// One indexed/scanned snapshot; `None` denotes failure/cancellation, never an empty folder.
    /// Progress carries size only and must not publish confirmed counts.
    pub summary: Option<FolderContentSummary>,
    /// Partial totals update the display only; they must not finish the request.
    pub complete: bool,
    /// Cancellation is not a service failure and must allow an immediate retry.
    pub cancelled: bool,
    /// The failure came from the service's state (busy, sizes still loading
    /// or unavailable, transport), not from this folder (access denied, path
    /// not found). Such folders retry as soon as their volume answers again.
    pub service_failure: bool,
    /// Invalidation epoch copied from the request — compared against the
    /// current `batch_invalidation_epoch` to detect staleness.
    pub request_epoch: u64,
    pub request_generation: u64,
}

/// The panel may claim a queued job before the list worker starts it.
pub type BatchSizeRequest = (PathBuf, u64, u64, BatchJob);

pub struct FolderSizeState {
    pub delete_activity: Arc<crate::infrastructure::delete_engine::activity::DeleteActivity>,
    pub size_sorting: SizeSortingState,
    pub selection_size: SelectionSizeState,
    pub req_sender: Sender<FolderSizeRequest>,
    pub res_receiver: Receiver<FolderSizeMessage>,
    pub cancel: Arc<AtomicBool>,
    pub latest_request_id: Arc<AtomicU64>,
    pub cache: LruCache<PathBuf, FolderContentSummary>,
    pub loading: FxHashSet<PathBuf>,
    pub active_requests: HashMap<PathBuf, ActiveFolderSizeRequest>,
    pub next_request_id: u64,
    pub failed_until: HashMap<PathBuf, Instant>,
    /// Paths in `failed_until` only because the service could not answer:
    /// they retry soon and are not shown as unavailable.
    pub service_failures: FxHashSet<PathBuf>,
    /// Last complete values shown in the details panel after invalidation.
    pub panel_stale_cache: LruCache<PathBuf, FolderContentSummary>,
    pub panel_deferred_revalidation: HashMap<PathBuf, Instant>,
    /// Diagnostics: how long the panel showed "calculating", and why.
    pub panel_wait_trace: PanelWaitTrace,

    // ── Batch worker for list-view folder sizes ──
    /// Sender for background batch requests.
    pub batch_req_sender: Sender<BatchSizeRequest>,
    /// Receiver for batch results (carries per-request epoch).
    pub batch_res_receiver: Receiver<BatchSizeResult>,
    /// Monotonic generation counter — incremented on cancel to invalidate queued requests.
    pub batch_generation: Arc<AtomicU64>,
    /// Paths already sent to batch worker, awaiting response.
    pub batch_loading: FxHashSet<PathBuf>,
    /// Display-only partial totals, never used as completed sizes.
    pub batch_progress: HashMap<PathBuf, u64>,
    pub batch_request_epochs: HashMap<PathBuf, u64>,
    pub batch_claims: HashMap<PathBuf, BatchClaim>,
    /// When the measurement in flight for a folder was requested: changes
    /// after that moment may be missing from its result.
    pub size_request_started: HashMap<PathBuf, Instant>,
    /// Dedicated LRU cache for list-view folder sizes (larger capacity).
    pub batch_cache: LruCache<PathBuf, u64>,
    /// Last confirmed totals, display only; survive invalidation and partial scans.
    pub display_size_cache: LruCache<PathBuf, DisplayFolderSize>,
    /// At most one index-only content probe; survives navigation until acknowledged.
    pub content_probe_pending: Option<PendingContentProbe>,
    /// Paths scheduled for one deferred re-invalidation.
    ///
    /// Handles the race condition where the search service's 2 s USN journal
    /// polling hasn't processed a file change before the client re-fetches
    /// the folder size, causing stale data to be permanently re-cached.
    pub pending_revalidation: HashMap<PathBuf, PendingFolderSizeRevalidation>,
    pub pending_revalidation_next_deadline: Option<Instant>,
    /// Consecutive batch failures per folder, for the retry backoff.
    pub batch_failure_attempts: HashMap<PathBuf, u32>,

    /// Per-path invalidation counter.  Incremented each time
    /// `invalidate_folder_size_cache(path)` is called.
    pub batch_invalidation_epoch: HashMap<PathBuf, u64>,
    pub batch_invalidation_last_prune: Instant,
}

impl FolderSizeState {
    pub fn dispatch_request(
        &mut self,
        folder_path: PathBuf,
        request_epoch: u64,
        now: Instant,
    ) -> bool {
        if self.delete_activity.affects(&folder_path) {
            return false;
        }
        if self.active_requests.remove(&folder_path).is_some() {
            self.cancel.store(true, Ordering::Release);
        }
        self.next_request_id = self.next_request_id.wrapping_add(1);
        if self.next_request_id == 0 {
            self.next_request_id = 1;
        }
        let request_id = self.next_request_id;
        self.latest_request_id.store(request_id, Ordering::Release);
        let request = FolderSizeRequest {
            folder_path: folder_path.clone(),
            request_epoch,
            request_id,
            preview_deadline: self.reserve_index_preview(&folder_path),
            queued_at: now,
        };
        if self.req_sender.send(request).is_err() {
            self.invalidate_latest_request(request_id);
            self.loading.remove(&folder_path);
            self.active_requests.remove(&folder_path);
            self.record_failure(folder_path, now);
            return false;
        }

        self.clear_failure(&folder_path);
        // A list request already running was sent earlier: keep its time.
        if self.is_batch_request_in_flight(&folder_path) {
            self.size_request_started
                .entry(folder_path.clone())
                .or_insert(now);
        } else {
            self.size_request_started.insert(folder_path.clone(), now);
        }
        // The preview now owns the displayed progress for this folder.
        self.batch_progress.remove(&folder_path);
        self.loading.insert(folder_path.clone());
        self.active_requests.insert(
            folder_path,
            ActiveFolderSizeRequest {
                request_id,
                deadline: now + FOLDER_SIZE_REQUEST_TIMEOUT,
            },
        );
        true
    }

    pub fn is_active_request(&self, folder_path: &PathBuf, request_id: u64) -> bool {
        self.active_requests
            .get(folder_path)
            .is_some_and(|active| active.request_id == request_id)
    }

    pub fn finish_request(&mut self, folder_path: &PathBuf, request_id: u64) -> bool {
        if !self.is_active_request(folder_path, request_id) {
            return false;
        }
        self.active_requests.remove(folder_path);
        self.loading.remove(folder_path);
        self.invalidate_latest_request(request_id);
        true
    }

    pub fn cancel_active_request(&mut self, folder_path: &PathBuf) -> bool {
        let active = self.active_requests.remove(folder_path);
        self.loading.remove(folder_path);
        if let Some(active) = active {
            self.invalidate_latest_request(active.request_id);
            self.cancel.store(true, Ordering::Release);
            true
        } else {
            false
        }
    }

    pub fn expire_requests(&mut self, now: Instant) -> Vec<PathBuf> {
        let expired: Vec<PathBuf> = self
            .active_requests
            .iter()
            .filter_map(|(path, active)| (active.deadline <= now).then_some(path.clone()))
            .collect();
        for path in &expired {
            if let Some(active) = self.active_requests.remove(path) {
                // A timed-out request for the previous selection must not
                // signal the shared cancellation flag to a newer request.
                if self.latest_request_id.load(Ordering::Acquire) == active.request_id {
                    self.cancel.store(true, Ordering::Release);
                }
                self.invalidate_latest_request(active.request_id);
            }
            self.loading.remove(path);
            self.cache.pop(path);
            self.record_failure(path.clone(), now);
        }
        expired
    }

    pub fn fail_all_requests(&mut self, now: Instant) -> Vec<PathBuf> {
        let paths: Vec<PathBuf> = self.active_requests.keys().cloned().collect();
        for path in &paths {
            if let Some(active) = self.active_requests.remove(path) {
                self.invalidate_latest_request(active.request_id);
            }
            self.loading.remove(path);
            self.cache.pop(path);
            self.record_failure(path.clone(), now);
        }
        if !paths.is_empty() {
            self.cancel.store(true, Ordering::Release);
        }
        paths
    }

    pub fn clear_failure(&mut self, folder_path: &PathBuf) {
        self.failed_until.remove(folder_path);
        self.service_failures.remove(folder_path);
    }

    pub fn record_failure(&mut self, folder_path: PathBuf, now: Instant) {
        self.reschedule_panel_revalidation_if_stale(&folder_path, now);
        self.service_failures.remove(&folder_path);
        self.failed_until
            .insert(folder_path, now + FOLDER_SIZE_FAILURE_RETRY_DELAY);
    }

    /// The service could not answer for the folder right now: it is asked
    /// again after the returned delay and shown as still calculating.
    pub fn record_service_failure(&mut self, folder_path: PathBuf, now: Instant) -> Duration {
        self.reschedule_panel_revalidation_if_stale(&folder_path, now);
        self.failed_until
            .insert(folder_path.clone(), now + FOLDER_SIZE_SERVICE_RETRY_DELAY);
        self.service_failures.insert(folder_path);
        FOLDER_SIZE_SERVICE_RETRY_DELAY
    }

    pub fn is_failure_active(&mut self, folder_path: &PathBuf, now: Instant) -> bool {
        match self.failed_until.get(folder_path).copied() {
            Some(deadline) if deadline > now => true,
            Some(_) => {
                self.failed_until.remove(folder_path);
                self.service_failures.remove(folder_path);
                false
            }
            None => false,
        }
    }

    /// A failure to show as unavailable, not one where the service only
    /// could not answer yet.
    pub fn is_failure_shown(&mut self, folder_path: &PathBuf, now: Instant) -> bool {
        self.is_failure_active(folder_path, now) && !self.service_failures.contains(folder_path)
    }

    /// Cancel all pending batch work and drain stale results.
    ///
    /// Call on every navigation or List→Grid switch to stop orphan
    /// slow-path scans from the previous folder.
    pub fn cancel_batch(&mut self) {
        self.size_sorting = SizeSortingState::default();
        self.selection_size = SelectionSizeState::default();
        // 0. Abort any in-flight single-folder full-tree scan so it
        //    doesn't keep running after the user navigates away.
        self.cancel.store(true, Ordering::Release);
        self.latest_request_id.store(0, Ordering::Release);
        // Navigation invalidates queued/active preview work immediately. Its
        // confirmed display survives, but partial caches must not become usable
        // simply because the loading flags were released.
        let now = Instant::now();
        let active_paths: Vec<_> = self.active_requests.drain().map(|(path, _)| path).collect();
        for path in active_paths {
            self.loading.remove(&path);
            self.cache.pop(&path);
            self.invalidate_calculated_folder_size(&path);
            self.reschedule_panel_revalidation_if_stale(&path, now);
        }

        // 1. Bump generation so the worker discards all queued requests
        //    from the previous folder (they carry the old generation).
        self.batch_generation.fetch_add(1, Ordering::Release);

        // 2. Signal the worker to abort any in-flight FindFirstFileExW scan.
        for claim in self.batch_claims.values() {
            claim.job.cancel.store(true, Ordering::Release);
        }

        // 3. Drain stale results so they don't leak into the new folder.
        while self.batch_res_receiver.try_recv().is_ok() {}

        // 4. Clear the dedup set so new requests for the same paths
        //    aren't incorrectly blocked.
        self.batch_loading.clear();
        self.batch_progress.clear();
        self.batch_request_epochs.clear();
        self.batch_claims.clear();
        self.size_request_started.clear();
        // A new folder starts every retry from the shortest delay.
        self.batch_failure_attempts.clear();

        // NOTE: pending_revalidation is intentionally NOT cleared here.
        // Revalidations are per-path and must survive navigation so they
        // can purge stale values that were re-cached from IPC or in-flight
        // scans that completed before the service updated its index.
    }

    fn invalidate_latest_request(&self, request_id: u64) {
        let _ = self.latest_request_id.compare_exchange(
            request_id,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }

    pub fn should_prune_invalidation_epochs(&self, now: Instant) -> bool {
        (!self.batch_invalidation_epoch.is_empty() || !self.size_request_started.is_empty())
            && (self.batch_invalidation_epoch.len() > INVALIDATION_EPOCH_PRUNE_THRESHOLD
                || now.duration_since(self.batch_invalidation_last_prune)
                    >= INVALIDATION_EPOCH_PRUNE_INTERVAL)
    }

    pub fn prune_stale_invalidation_epochs(&mut self, now: Instant) {
        self.batch_invalidation_last_prune = now;

        let loading = &self.loading;
        let active_requests = &self.active_requests;
        let batch_loading = &self.batch_loading;
        let cache = &self.cache;
        let batch_cache = &self.batch_cache;
        let pending_revalidation = &self.pending_revalidation;

        self.size_request_started
            .retain(|path, _| loading.contains(path) || batch_loading.contains(path));
        self.batch_invalidation_epoch.retain(|path, _| {
            loading.contains(path)
                || active_requests.contains_key(path)
                || batch_loading.contains(path)
                || cache.contains(path)
                || batch_cache.contains(path)
                || pending_revalidation.contains_key(path)
        });
    }
}

#[cfg(test)]
mod tests;
