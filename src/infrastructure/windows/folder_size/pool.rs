//! Reserve workers across all simultaneous folder scans. A task may process
//! many folders, so queuing behind another scan can mean waiting for its end.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

pub(super) struct ScanPool {
    pub(super) threads: rayon::ThreadPool,
    available: AtomicUsize,
}

impl ScanPool {
    pub(super) fn shared() -> &'static Self {
        static POOL: OnceLock<ScanPool> = OnceLock::new();
        POOL.get_or_init(|| {
            let cpus = std::thread::available_parallelism().map_or(4, usize::from);
            Self::new(cpus.clamp(4, 6))
        })
    }

    pub(super) fn new(count: usize) -> Self {
        let threads = rayon::ThreadPoolBuilder::new()
            .num_threads(count)
            .stack_size(512 * 1024)
            .thread_name(|i| format!("folder-size-{i}"))
            .build()
            .expect("Failed to create folder-size rayon thread pool");
        Self {
            available: AtomicUsize::new(threads.current_num_threads()),
            threads,
        }
    }

    pub(super) fn try_reserve(&self) -> Option<Slot<'_>> {
        self.available
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .ok()
            .map(|_| Slot(&self.available))
    }
}

pub(super) struct Slot<'a>(&'a AtomicUsize);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}
