//! The search index can count whole trees before local checks finish. It
//! cannot tell whether an item is old enough, unchanged or open for writing.
//! Its answers are for progress only and never determine what can be removed.

use super::{CleanupScanJob, SharedCleanupScanProgress};
use crate::infrastructure::{global_search::FolderSizeClient, indexing_drives};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const CATEGORY_TIMEOUT: Duration = Duration::from_millis(500);

pub(super) struct Estimates {
    requests: mpsc::Sender<usize>,
}

impl Estimates {
    /// A single serial client per scan. Neither IPC nor its timeout is on
    /// the path to the review screen.
    pub fn start(job: &CleanupScanJob, index_roots: Vec<Vec<PathBuf>>) -> Option<Self> {
        if !index_roots
            .iter()
            .flatten()
            .any(|root| indexing_drives::covers_path(root))
        {
            return None;
        }
        let cancel = Arc::clone(&job.cancel);
        let progress = Arc::clone(&job.progress);
        let (requests, receiver) = mpsc::channel::<usize>();
        crate::spawn_named("cleanup-index", move || {
            let client = FolderSizeClient::default();
            for index in receiver {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let roots = &index_roots[index];
                if roots.is_empty() {
                    continue;
                }
                estimate(&progress, &cancel, index, roots, |root, stop| {
                    if !indexing_drives::covers_path(root) {
                        return None;
                    }
                    client.folder_size(root, stop).ok()
                });
            }
        })
        .ok()?;
        Some(Self { requests })
    }

    pub fn request(&self, index: usize) {
        let _ = self.requests.send(index);
    }
}

fn estimate(
    progress: &SharedCleanupScanProgress,
    cancel: &AtomicBool,
    index: usize,
    roots: &[PathBuf],
    mut lookup: impl FnMut(&Path, &dyn Fn() -> bool) -> Option<(u64, u64, u64)>,
) {
    let deadline = Instant::now() + CATEGORY_TIMEOUT;
    let stop = || {
        cancel.load(Ordering::Relaxed)
            || Instant::now() >= deadline
            || !progress
                .lock()
                .is_ok_and(|p| p.category_index == Some(index))
    };
    // An incomplete result for a multi-root category would be misleading.
    let total = roots.iter().try_fold(0u64, |sum, root| {
        if stop() {
            return None;
        }
        let (_, files, folders) = lookup(root, &stop)?;
        sum.checked_add(files)?.checked_add(folders)
    });
    if let Ok(mut p) = progress.lock() {
        if p.category_index == Some(index)
            && !cancel.load(Ordering::Relaxed)
            && Instant::now() < deadline
        {
            p.category_indexed = total.filter(|&n| n > 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_size_session_counts_all_roots_and_ignores_a_partial_service_result() {
        use mtt_search_protocol::SearchResponse;
        let roots = [PathBuf::from(r"X:\first"), PathBuf::from(r"X:\second")];
        let reply = |i: usize| SearchResponse::FolderSize {
            path: roots[i].to_string_lossy().into_owned(),
            total_size: 4096,
            file_count: 100 + i as u64,
            folder_count: 3,
        };
        let (client, _server) = FolderSizeClient::with_test_replies([
            reply(0),
            reply(1),
            reply(0),
            SearchResponse::Error("Index refresh pending".into()),
        ]);
        let progress = SharedCleanupScanProgress::default();
        progress.lock().unwrap().category_index = Some(0);
        let cancel = AtomicBool::new(false);
        for expected in [Some(207), None] {
            estimate(&progress, &cancel, 0, &roots, |root, stop| {
                client.folder_size(root, stop).ok()
            });
            let p = progress.lock().unwrap();
            assert_eq!(p.category_indexed, expected);
            assert_eq!((p.examined, p.entries_seen, p.bytes_found), (0, 0, 0));
        }
    }

    #[test]
    fn a_silent_index_retires_the_session_at_the_category_deadline() {
        // Leave a negotiated local pipe open without replying to the query.
        let (client, _server) = FolderSizeClient::with_test_replies([]);
        let progress = SharedCleanupScanProgress::default();
        progress.lock().unwrap().category_index = Some(0);
        let cancel = AtomicBool::new(false);
        let roots = [PathBuf::from(r"X:\first"), PathBuf::from(r"X:\second")];
        let started = Instant::now();
        estimate(&progress, &cancel, 0, &roots, |root, stop| {
            assert_eq!(root, roots[0]);
            assert_eq!(client.folder_size(root, stop).unwrap_err(), "cancelled");
            assert!(stop());
            None
        });
        assert!(started.elapsed() >= CATEGORY_TIMEOUT);
        assert!(client.idle_time_left().is_none());
        assert!(!cancel.load(Ordering::Relaxed));
        assert_eq!(progress.lock().unwrap().category_indexed, None);
    }

    #[test]
    fn only_a_complete_current_estimate_is_displayed_and_it_never_changes_verified_totals() {
        let progress = SharedCleanupScanProgress::default();
        {
            let mut p = progress.lock().unwrap();
            p.category_index = Some(1);
            p.examined = 50;
            p.entries_seen = 2;
            p.bytes_found = 7;
        }
        let roots = [PathBuf::from("one"), PathBuf::from("two")];
        let cancel = AtomicBool::new(false);
        estimate(&progress, &cancel, 1, &roots, |_, _| Some((8000, 98, 2)));
        assert_eq!(progress.lock().unwrap().category_indexed, Some(200));
        estimate(&progress, &cancel, 0, &roots, |_, _| {
            panic!("stale request")
        });
        assert_eq!(progress.lock().unwrap().category_indexed, Some(200));
        estimate(&progress, &cancel, 1, &roots, |path, _| {
            (path == roots[0]).then_some((8000, 98, 2))
        });
        assert_eq!(progress.lock().unwrap().category_indexed, None);
        estimate(&progress, &cancel, 1, &roots, |_, _| Some((7, u64::MAX, 1)));
        let p = progress.lock().unwrap();
        assert_eq!(p.category_indexed, None);
        assert_eq!((p.examined, p.entries_seen, p.bytes_found), (50, 2, 7));
    }

    #[test]
    fn a_late_service_reply_is_discarded_on_cancellation_or_category_change() {
        for closing in [false, true] {
            let progress = SharedCleanupScanProgress::default();
            progress.lock().unwrap().category_index = Some(0);
            let cancel = AtomicBool::new(false);
            let roots = [PathBuf::from("one"), PathBuf::from("two")];
            estimate(&progress, &cancel, 0, &roots, |path, stop| {
                assert_eq!(path, roots[0]);
                assert!(!stop());
                if closing {
                    cancel.store(true, Ordering::Relaxed);
                } else {
                    progress.lock().unwrap().category_index = Some(1);
                }
                assert!(stop());
                Some((100, 10, 1))
            });
            assert_eq!(progress.lock().unwrap().category_indexed, None);
        }
    }
}
