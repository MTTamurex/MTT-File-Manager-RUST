use super::{CoverScan, Request};
use lru::LruCache;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const RETRY_DELAY: Duration = Duration::from_secs(2);
const MAX_RETRIES: u8 = 3;

/// All retries use the same delay, so the oldest insertion is due first.
/// Each resolver owns its queue and remains available for unrelated lookups.
pub(super) struct ScanRetries(LruCache<PathBuf, (Instant, u8)>);

impl Default for ScanRetries {
    fn default() -> Self {
        Self(LruCache::new(NonZeroUsize::new(256).unwrap()))
    }
}

impl ScanRetries {
    pub(super) fn schedule(&mut self, folder: PathBuf, attempts: u8) {
        if attempts < MAX_RETRIES {
            self.0
                .put(folder, (Instant::now() + RETRY_DELAY, attempts + 1));
        }
    }

    pub(super) fn receive(&self, requests: &Receiver<Request>) -> Option<Request> {
        let Some((folder, (due, _))) = self.0.peek_lru() else {
            return requests.recv().ok();
        };
        match requests.recv_timeout(due.saturating_duration_since(Instant::now())) {
            Ok(request) => Some(request),
            Err(RecvTimeoutError::Disconnected) => None,
            Err(RecvTimeoutError::Timeout) => Some((folder.clone(), CoverScan::Discover)),
        }
    }

    pub(super) fn take(&mut self, folder: &Path) -> u8 {
        self.0.pop(folder).map_or(0, |(_, attempts)| attempts)
    }
}

#[test]
fn folder_preview_scan_retries_are_bounded_and_do_not_block_other_folders() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut retries = ScanRetries::default();
    let folder = PathBuf::from("folder");
    let other = (PathBuf::from("other"), CoverScan::Validate);
    retries.schedule(folder.clone(), 0);
    tx.send(other.clone()).unwrap();
    assert_eq!(retries.receive(&rx), Some(other));
    for attempt in 1..=MAX_RETRIES {
        retries.0.peek_mut(&folder).unwrap().0 = Instant::now();
        assert_eq!(
            retries.receive(&rx),
            Some((folder.clone(), CoverScan::Discover))
        );
        assert_eq!(retries.take(&folder), attempt);
        retries.schedule(folder.clone(), attempt);
    }
    assert!(retries.0.is_empty());
    retries.schedule(folder.clone(), 0);
    drop(tx);
    assert_eq!(retries.receive(&rx), None);
}
