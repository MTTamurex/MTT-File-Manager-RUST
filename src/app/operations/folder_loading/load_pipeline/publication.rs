use super::Load;
use crate::domain::file_entry::FileEntry;
use crate::infrastructure::directory_index::{DirectoryMeta, IndexedFile};
use std::sync::Arc;

impl Load<'_> {
    // Acknowledging the version both panels observed is harmless. A new
    // event invalidates both observations, even if already acknowledged.
    pub(super) fn current(&self) -> bool {
        self.active()
            && self
                .job
                .directory_dirty_registry
                .version(&self.path)
                .is_none_or(|version| Some(version) == self.job.observation.version())
            && !self.job.observation.changed()
    }

    pub(super) fn can_reuse_listing(&self) -> bool {
        // A recursive invalidation can block a child without marking that
        // child's exact path dirty. A fresh disk scan can still replace it.
        !self.job.observation.was_dirty()
            && self.current()
            && self
                .job
                .directory_index_opt
                .as_ref()
                .is_none_or(|index| !index.requires_rescan(&self.path))
    }

    pub(super) fn read_memory(&self) -> Option<(Arc<Vec<FileEntry>>, u64, usize)> {
        let last = self.job.publication_order.lock();
        if !self.can_reuse_listing() {
            return None;
        }
        let (entries, timestamp) = self
            .job
            .directory_cache
            .listing(&self.path, Some(self.view))?;
        Some((entries, timestamp, *last))
    }

    pub(super) fn read_index(&self) -> Option<(DirectoryMeta, Vec<IndexedFile>, usize)> {
        if self.view.cloud || self.view.show_hidden {
            return None;
        }
        let index = self.job.directory_index_opt.as_ref()?;
        // A writer rechecks the scan after SQLite returns. Wait until it has
        // either accepted or withdrawn its rows before reading them.
        let last = self.job.publication_order.lock();
        if !self.can_reuse_listing() {
            return None;
        }
        let (meta, files) = index.get_directory(&self.path)?;
        Some((meta, files, *last))
    }

    // Filesystem validation runs without the per-path lock. Its result
    // applies only to the version we read, even if this job is the newer one.
    pub(super) fn can_replay(&self, revision: usize) -> bool {
        *self.job.publication_order.lock() == revision && self.can_reuse_listing()
    }

    pub(super) fn invalidate_stale(&self, revision: usize, invalidate_memory: bool) {
        let mut last = self.job.publication_order.lock();
        if *last != revision || *last > self.job.my_gen || !self.can_reuse_listing() {
            return;
        }
        *last = self.job.my_gen;
        if invalidate_memory {
            self.job.directory_cache.invalidate(&self.path);
        }
        if let Some(index) = &self.job.directory_index_opt {
            let _ = index.invalidate(&self.path);
        }
    }

    // An index hit has no new disk information. It must neither replace a
    // subsequent scan nor advance the generation ahead of an in-flight scan.
    pub(super) fn cache_index_hit(&self, revision: usize, memory: Option<Vec<FileEntry>>) {
        let last = self.job.publication_order.lock();
        if *last == revision && *last <= self.job.my_gen {
            self.job.directory_cache.put_listing(
                self.path.clone(),
                memory,
                Some(self.view),
                || self.can_reuse_listing(),
            );
        }
    }

    pub(super) fn publish(&self, memory: Option<Vec<FileEntry>>, files: Option<Vec<IndexedFile>>) {
        let scan_ms = self.scan_start.elapsed().as_millis() as u64;
        // Generations are globally ordered, but each panel has its own
        // cancellation flag. Serialize only overlapping writes to this path.
        let mut last = self.job.publication_order.lock();
        if *last > self.job.my_gen || !self.current() {
            return;
        }
        *last = self.job.my_gen;

        // Keep the dirty marker until the index is ready, including when the
        // listing is too large for memory and the next load will use SQLite.
        let index = self.job.directory_index_opt.as_ref();
        let index_ok = index.is_none_or(|di| match files.as_deref() {
            Some(rows) => di.put_directory(&self.path, rows, scan_ms).is_ok(),
            // The index cannot represent hidden flags. A complete scan with
            // hidden files enabled still supersedes its old visible-only rows.
            None => di.invalidate(&self.path).is_ok(),
        });
        drop(files);
        let stored = self.job.directory_cache.put_listing(
            self.path.clone(),
            if index_ok { memory } else { None },
            Some(self.view),
            || self.current(),
        );
        if !stored || !index_ok {
            // Invalidation or cancellation during the write: no newer loader
            // can have published here while we hold the per-directory lock.
            if let Some(di) = index.filter(|_| !self.job.show_hidden) {
                let _ = di.invalidate(&self.path);
            }
            return;
        }
        if self.active() && !self.job.observation.changed() {
            self.job
                .directory_dirty_registry
                .clear_dirty_if_version(&self.path, self.job.observation.version());
        }
    }
}
