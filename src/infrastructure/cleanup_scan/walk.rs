//! Bound the number of simultaneous handle checks. Only the read-only scan
//! uses this pool. Every batch finishes while its parent is still pinned.

use super::measurement::{self, MeasureError};
use super::{CleanupCategory, CleanupScanJob};
use crate::infrastructure::cleanup_rules::accepts_entry;
use crate::infrastructure::delete_engine::permanent::on_local_solid_state;
use parking_lot::RwLock;
use rayon::prelude::*;
use std::fs::{DirEntry, Metadata, ReadDir};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

const BATCH: usize = 128;
const MAX_WORKERS: usize = 8;

pub(super) struct ScanPool {
    threads: rayon::ThreadPool,
    files: RwLock<()>,
}

impl ScanPool {
    pub(super) fn new(threads: usize) -> Option<Self> {
        let threads = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("cleanup-scan-{i}"))
            .build()
            .ok()?;
        Some(Self {
            threads,
            files: RwLock::new(()),
        })
    }
}

pub(super) fn scan_pool(categories: &[CleanupCategory]) -> Option<ScanPool> {
    let threads = std::thread::available_parallelism()
        .ok()?
        .get()
        .min(MAX_WORKERS);
    let mut roots = categories.iter().flat_map(|c| &c.roots).peekable();
    if threads < 2 || roots.peek().is_none() || !roots.all(|path| on_local_solid_state(path)) {
        return None;
    }
    ScanPool::new(threads)
}

#[derive(Clone, Copy)]
pub(super) struct Scan<'a> {
    pub job: &'a CleanupScanJob,
    pub pool: Option<&'a ScanPool>,
}

pub(super) enum Level<'a> {
    /// A rejected item here does not disqualify its siblings.
    Root {
        category: &'a CleanupCategory,
        remaining: usize,
    },
    /// Every child has to pass before its parent can be offered for cleanup.
    Children(usize),
}

struct Pending {
    path: PathBuf,
    metadata: Metadata,
}

pub(super) struct Snapshot {
    pub size: u64,
    pub modified_unix: u64,
    pub metadata_stamp: u64,
}

impl Scan<'_> {
    fn cancelled(self) -> bool {
        self.job.cancel.load(Ordering::Relaxed)
    }

    fn prepare(
        self,
        entry: std::io::Result<DirEntry>,
        level: &Level<'_>,
        depth: usize,
    ) -> Result<Pending, MeasureError> {
        let entry = entry?;
        let metadata = entry.metadata()?;
        measurement::check_metadata(&metadata, depth, self.job.cutoff_unix)?;
        let path = entry.path();
        if let Level::Root { category, .. } = level {
            if !category.contains_path(&path)
                || !accepts_entry(category.id, &path, metadata.is_dir())
            {
                return Err(MeasureError::Unverified);
            }
        }
        Ok(Pending { path, metadata })
    }

    fn inspect(self, item: &Pending, depth: usize) -> Result<Snapshot, MeasureError> {
        let check = || {
            let measured = measurement::scan_entry(self, &item.path, &item.metadata, depth)?;
            // Close the handle before releasing the guard or keeping a result.
            Ok(Snapshot {
                size: measured.size,
                modified_unix: measured.entry.modified_unix(),
                metadata_stamp: measured.metadata_stamp,
            })
        };
        // Two hard links, even in different subtrees, can conflict with our
        // own handles. Retry sharing violations once with all other scan file
        // handles closed. Never hold this lock across directory recursion.
        let Some(pool) = self.pool.filter(|_| !item.metadata.is_dir()) else {
            return check();
        };
        let shared = pool.files.read();
        let result = check();
        drop(shared);
        if matches!(result, Err(MeasureError::InUse)) {
            let _exclusive = pool.files.write();
            return check();
        }
        result
    }

    /// Returns true only when an extra eligible root item was omitted.
    pub fn visit(
        self,
        mut entries: ReadDir,
        mut level: Level<'_>,
        mut accept: impl FnMut(PathBuf, bool, Snapshot),
    ) -> Result<bool, MeasureError> {
        let depth = match level {
            Level::Root { .. } => 0,
            Level::Children(depth) => depth,
        };
        let mut batch = Vec::new();
        loop {
            let limit = match level {
                Level::Root { remaining, .. } => BATCH.min(remaining + 1),
                Level::Children(_) => BATCH,
            };
            let mut read = 0;
            for entry in entries.by_ref().take(limit) {
                if self.cancelled() {
                    return Err(MeasureError::Unverified);
                }
                read += 1;
                if let Ok(mut progress) = self.job.progress.lock() {
                    progress.examined += 1;
                }
                // Reject recent children from directory metadata before
                // opening older siblings. The handle check still runs later.
                match self.prepare(entry, &level, depth) {
                    Ok(item) => batch.push(item),
                    Err(_) if depth == 0 => continue,
                    Err(error) => return Err(error),
                }
            }
            if read == 0 {
                return Ok(false);
            }

            // Short-circuit a rejected subtree. At the root each sibling
            // remains independently eligible, in enumeration order.
            let inspect = |item: Pending| match self.inspect(&item, depth) {
                Ok(snapshot) => Some(Ok((item.path, item.metadata.is_dir(), snapshot))),
                Err(_) if depth == 0 && !self.cancelled() => None,
                Err(error) => Some(Err(error)),
            };
            let measurements: Result<Vec<_>, _> =
                if let Some(pool) = self.pool.filter(|_| batch.len() > 1) {
                    pool.threads
                        .install(|| batch.par_drain(..).filter_map(inspect).collect())
                } else {
                    batch.drain(..).filter_map(inspect).collect()
                };
            for (path, is_dir, snapshot) in measurements? {
                if self.cancelled() {
                    return Err(MeasureError::Unverified);
                }
                if let Level::Root { remaining, .. } = &mut level {
                    if *remaining == 0 {
                        return Ok(true);
                    }
                    *remaining -= 1;
                }
                accept(path, is_dir, snapshot);
            }
            if read < limit {
                return Ok(false);
            }
        }
    }
}
