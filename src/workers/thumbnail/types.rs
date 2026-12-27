//! Types for thumbnail worker system
//!
//! This module contains the core data structures used by the thumbnail system.

use crate::infrastructure::io_priority::IOPriority;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// Legacy alias for backwards compatibility with old ThumbnailPriority enum
/// High -> Interactive, Low -> Prefetch
pub type ThumbnailPriority = IOPriority;

/// The file epoch identifies a revision, while the load ID identifies a
/// particular UI request for that revision. Scans and deferred retries can
/// produce pixels independently, without owning a UI loading marker.
pub type ThumbnailLoadId = std::num::NonZeroU64;

pub struct ThumbnailWorkerResult {
    pub load_id: Option<ThumbnailLoadId>,
    pub data: crate::domain::thumbnail::ThumbnailData,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThumbnailRequestSource {
    Normal,
    BulkScan,
}

impl ThumbnailRequestSource {
    /// A scan can be cancelled after a worker claims a promoted request.
    /// Keep extracting while either the scan or the panel still needs it.
    pub(super) fn cancelled(
        self,
        active_bulk_session: Option<u64>,
        bulk_session: &AtomicU64,
        gate: &super::ThumbnailGenerationGate,
        generation: usize,
    ) -> bool {
        let scanning =
            active_bulk_session.is_some_and(|id| id == bulk_session.load(Ordering::Relaxed));
        !scanning && (self == Self::BulkScan || !gate.accepts(generation))
    }
}

#[test]
fn a_claimed_shared_request_lives_until_both_consumers_cancel() {
    use super::ThumbnailGenerationGate;
    use ThumbnailRequestSource::{BulkScan, Normal};
    let gate = ThumbnailGenerationGate::default();
    gate.set_visible_generations(8, 2);
    let current = AtomicU64::new(4);
    assert!(!Normal.cancelled(None, &current, &gate, 2));
    assert!(!Normal.cancelled(Some(3), &current, &gate, 2));
    assert!(BulkScan.cancelled(Some(3), &current, &gate, 2));
    gate.set_visible_generations(8, 5);
    assert!(Normal.cancelled(Some(3), &current, &gate, 2));
    assert!(Normal.cancelled(None, &current, &gate, 2));
    assert!(!Normal.cancelled(Some(4), &current, &gate, 2));
    assert!(!BulkScan.cancelled(Some(4), &current, &gate, 2));
}

/// Thumbnail request with priority and metadata
#[derive(Debug, Clone)]
pub struct ThumbnailRequest {
    pub path: PathBuf,
    pub generation: usize,
    pub size: u32,
    pub request_epoch: u64,
    pub load_id: Option<ThumbnailLoadId>,
    pub priority: IOPriority,
    pub directory_index: Option<usize>,
    /// File modification time (seconds since UNIX_EPOCH) from folder enumeration.
    /// When > 0, avoids redundant std::fs::metadata() syscalls on HDD.
    /// When 0, falls back to reading metadata from disk.
    pub modified: u64,
    pub source: ThumbnailRequestSource,
    pub track_bulk_progress: bool,
    /// Original priority assigned by the bulk scan. When the same path is
    /// promoted to a visible request and later survives a navigation cleanup,
    /// this lets the queue restore the bulk work to its initial priority.
    pub bulk_priority: Option<IOPriority>,
    pub bulk_session: Option<u64>,
    pub queued_at: Instant,
    /// PERF-03: monotonic enqueue counter from the queue. Stable FIFO
    /// tie-break for requests with identical effective priority and
    /// directory index; preserved across merge/promote so the original
    /// request order is kept.
    pub seq: u64,
}

impl ThumbnailRequest {
    /// A replacement can have an older timestamp. Only combine timestamps
    /// within one revision; a deferred probe may still carry the old value.
    pub(super) fn merge_file_version(&mut self, epoch: u64, modified: u64) {
        if epoch > self.request_epoch {
            self.request_epoch = epoch;
            self.modified = modified;
        } else if epoch == self.request_epoch {
            self.modified = self.modified.max(modified);
        }
    }
}
