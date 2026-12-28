use super::{cached_covers, Load};
use crate::domain::file_entry::{is_archive_extension, FileEntry};
use crate::infrastructure::adaptive_batch::{AdaptiveBatchConfig, AdaptiveBatchTracker};
use crate::infrastructure::directory_cache::{DirectoryCache, MAX_TOTAL_CACHED_ITEMS};
use crate::infrastructure::directory_index::IndexedFile;
use crate::infrastructure::onedrive;
use std::time::Instant;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN};

#[cfg(test)]
mod directory_cache_tests;

/// Only a complete listing can replace the cache. The index needs its own
/// smaller records even after we have discarded the memory candidate.
struct Listing {
    memory: Option<Vec<FileEntry>>,
    index: IndexAction,
}

enum IndexAction {
    Write(Vec<IndexedFile>),
    Replay(usize),
    Skip,
}

impl Listing {
    fn new(visible_count: Option<usize>, index: IndexAction) -> Self {
        // Only use exact, filtered counts here. The index hint can be stale.
        let count = visible_count.unwrap_or(0);
        Self {
            memory: DirectoryCache::fits(count).then(|| Vec::with_capacity(count)),
            index,
        }
    }

    fn record(&mut self, batch: &[FileEntry]) {
        if let Some(entries) = &mut self.memory {
            let count = entries.len() + batch.len();
            if DirectoryCache::fits(count) {
                if count > entries.capacity() {
                    let capacity = (2 * entries.capacity()).clamp(count, MAX_TOTAL_CACHED_ITEMS);
                    entries.reserve_exact(capacity - entries.len());
                }
                entries.extend_from_slice(batch);
            } else {
                self.memory = None;
            }
        }
        if let IndexAction::Write(files) = &mut self.index {
            files.extend(batch.iter().map(|entry| IndexedFile {
                name: entry.name.clone(),
                size: entry.size,
                modified: entry.modified,
                is_dir: entry.is_dir,
                created: entry.created.unwrap_or(0),
            }));
        }
    }

    fn superseded(&self, load: &Load<'_>) -> bool {
        // The final publication takes the lock and checks again. Streaming
        // should never wait for another panel's SQLite transaction.
        load.job.publication_order.try_lock().is_some_and(|last| {
            *last > load.job.my_gen
                || matches!(self.index, IndexAction::Replay(revision) if *last != revision)
        })
    }
}

pub(super) struct Batches<'a> {
    load: &'a Load<'a>,
    tracker: AdaptiveBatchTracker,
    started: Instant,
    pending: Vec<FileEntry>,
    listing: Option<Listing>,
}

impl<'a> Batches<'a> {
    fn new(load: &'a Load<'a>, listing: Option<Listing>) -> Self {
        let tracker = AdaptiveBatchTracker::new(AdaptiveBatchConfig { ..load.config });
        Self {
            load,
            tracker,
            started: Instant::now(),
            pending: Vec::new(),
            listing,
        }
    }

    pub(super) fn disk(load: &'a Load<'a>, visible_count: Option<usize>) -> Self {
        let job = load.job;
        let can_publish = load.current()
            && job
                .publication_order
                .try_lock()
                .is_none_or(|last| *last <= job.my_gen);
        let listing = can_publish.then(|| {
            let index = if !job.show_hidden && job.directory_index_opt.is_some() {
                IndexAction::Write(Vec::with_capacity(visible_count.unwrap_or_default()))
            } else {
                IndexAction::Skip
            };
            Listing::new(visible_count, index)
        });
        Self::new(load, listing)
    }

    pub(super) fn indexed(load: &'a Load<'a>, count: usize, revision: usize) -> Self {
        Self::new(
            load,
            Some(Listing::new(Some(count), IndexAction::Replay(revision))),
        )
    }

    pub(super) fn cached(load: &'a Load<'a>, mut entries: &[FileEntry]) {
        let mut batches = Self::new(load, None);
        while !entries.is_empty() && load.active() {
            let (chunk, rest) = entries.split_at(batches.tracker.batch_size().min(entries.len()));
            if !batches.send(chunk.to_vec()) {
                return;
            }
            entries = rest;
        }
        load.complete();
    }

    pub(super) fn push_disk_entry(
        &mut self,
        name: String,
        attributes: u32,
        size: u64,
        modified: u64,
        created: Option<u64>,
        is_onedrive: bool,
    ) -> bool {
        let is_archive = is_archive_extension(&name);
        let is_dir = attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 || is_archive;
        self.push(FileEntry {
            path: self.load.path.join(&name),
            name,
            is_dir,
            size: if is_dir && !is_archive { 0 } else { size },
            modified,
            created,
            folder_cover: None,
            drive_info: None,
            sync_status: onedrive::get_sync_status(attributes, is_onedrive),
            is_hidden: attributes & FILE_ATTRIBUTE_HIDDEN.0 != 0,
            recycle_bin: None,
        })
    }

    pub(super) fn push(&mut self, entry: FileEntry) -> bool {
        if self.pending.is_empty() {
            self.pending.reserve(self.tracker.batch_size());
        }
        self.pending.push(entry);
        self.pending.len() < self.tracker.batch_size() || self.flush()
    }

    fn flush(&mut self) -> bool {
        let pending = std::mem::take(&mut self.pending);
        pending.is_empty() || self.send(pending)
    }

    pub(super) fn send(&mut self, mut batch: Vec<FileEntry>) -> bool {
        if !self.load.active() {
            return false;
        }
        // A watcher can invalidate shared listings without cancelling this
        // panel's stream. Finish the stream but release both candidates.
        if self.load.job.observation.changed()
            || self
                .listing
                .as_ref()
                .is_some_and(|listing| listing.superseded(self.load))
        {
            self.listing = None;
        }
        if let Some(listing) = &mut self.listing {
            listing.record(&batch);
        }
        let job = self.load.job;
        let count = batch.len();
        cached_covers::attach(&job.app_state_db, &mut batch);
        if !self.load.active() || job.file_entry_sender.send((job.my_gen, batch)).is_err() {
            return false;
        }
        self.tracker.record_batch(self.started.elapsed(), count);
        self.started = Instant::now();
        job.ctx.request_repaint();
        true
    }

    pub(super) fn finish(mut self) {
        if self.flush() && self.load.complete() {
            if let Some(listing) = self.listing {
                match listing.index {
                    IndexAction::Replay(revision) => {
                        self.load.cache_index_hit(revision, listing.memory)
                    }
                    IndexAction::Write(files) => self.load.publish(listing.memory, Some(files)),
                    IndexAction::Skip => self.load.publish(listing.memory, None),
                }
            }
        }
    }
}

impl Load<'_> {
    pub(super) fn complete(&self) -> bool {
        if !self.active()
            || self
                .job
                .file_entry_sender
                .send((self.job.my_gen, Vec::new()))
                .is_err()
        {
            return false;
        }
        self.job.ctx.request_repaint();
        true
    }
}
