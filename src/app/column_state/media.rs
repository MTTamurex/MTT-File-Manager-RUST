//! Original pixel dimensions shared by Gallery, detailed lists, sorting and grouping.
use super::RETRY_DELAY;
use crate::domain::file_entry::{FileEntry, FileVersion, SyncStatus};
use crate::infrastructure::disk_cache::{
    media_dimensions::{Key, Store},
    ThumbnailDiskCache,
};
use crate::infrastructure::windows::{column_properties::PropertyReadError, metadata::dimensions};
use eframe::egui;
use lru::LruCache;
use once_cell::sync::OnceCell;
use parking_lot::Mutex;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, OnceLock, Weak,
};
use std::time::{Duration, Instant};

mod listing;
pub(super) use listing::{Cell, Listing};
mod viewport;
pub(super) use viewport::Viewport;
#[cfg(test)]
mod tests;

#[derive(Clone, Default)]
pub(crate) struct Cache(Arc<Shared>);

#[derive(Default)]
struct Shared {
    entries: OnceLock<Mutex<LruCache<PathBuf, Entry>>>,
    changed: AtomicBool,
    disk: Option<Store>,
}

struct Entry {
    version: FileVersion,
    confirmed_local: bool,
    result: Arc<OnceCell<Reading>>,
    queued: Weak<Load>,
}

#[derive(Clone, Copy)]
struct Reading {
    size: Option<[u32; 2]>,
    retry_at: Option<Instant>,
}

impl Reading {
    fn known(size: [u32; 2]) -> Self {
        Self {
            size: Some(size),
            retry_at: None,
        }
    }
}

impl Entry {
    fn new(version: FileVersion, confirmed_local: bool) -> Self {
        Self {
            version,
            confirmed_local,
            result: Arc::default(),
            queued: Weak::new(),
        }
    }
}

struct Load {
    path: PathBuf,
    version: FileVersion,
    result: Arc<OnceCell<Reading>>,
}

impl Cache {
    pub(super) fn with_disk(cache: Arc<ThumbnailDiskCache>) -> Self {
        Self(Arc::new(Shared {
            disk: Store::start(cache),
            ..Default::default()
        }))
    }

    fn entries(&self) -> &Mutex<LruCache<PathBuf, Entry>> {
        self.0
            .entries
            .get_or_init(|| Mutex::new(LruCache::new(NonZeroUsize::new(32_768).unwrap())))
    }

    fn entry<'a>(entries: &'a mut LruCache<PathBuf, Entry>, item: &FileEntry) -> &'a mut Entry {
        let version = FileVersion::from(item);
        let confirmed_local = matches!(
            item.sync_status,
            SyncStatus::Pinned | SyncStatus::LocallyAvailable
        );
        let new = || Entry::new(version, confirmed_local);
        let entry = entries.get_or_insert_mut_ref(item.path.as_path(), new);
        // A late provider badge can make a previously skipped file readable
        // without changing its timestamp, size or creation time.
        let became_local = confirmed_local && !entry.confirmed_local;
        if entry.version != version
            || (became_local && entry.result.get().is_none_or(|read| read.size.is_none()))
            || entry
                .result
                .get()
                .and_then(|r| r.retry_at)
                .is_some_and(|at| at <= Instant::now())
        {
            *entry = new();
        }
        entry
    }

    fn restore(&self, result: &OnceCell<Reading>, size: [u32; 2]) {
        if result.set(Reading::known(size)).is_ok() {
            self.0.changed.store(true, Ordering::Release);
        }
    }

    fn publish(
        &self,
        path: &Path,
        version: FileVersion,
        result: &Arc<OnceCell<Reading>>,
        size: [u32; 2],
    ) {
        let save = self
            .0
            .disk
            .as_ref()
            .and_then(|store| Key::new(path, version).map(|key| (store, key)));
        // Serialize enqueueing with invalidate(). An old worker must never
        // repopulate a replaced file, even in the same second.
        let mut entries = self.entries().lock();
        let Some(entry) = entries
            .peek_mut(path)
            .filter(|e| Arc::ptr_eq(result, &e.result))
        else {
            return;
        };
        // Gallery can succeed after a writer closes, before a deferred
        // column's retry deadline. Replace only that exact negative result.
        if result.get().is_some_and(|read| read.size.is_none()) {
            entry.result = Arc::new(OnceCell::with_value(Reading::known(size)));
            entry.queued = Weak::new();
        }
        self.0.changed.store(true, Ordering::Release);
        if let Some((store, key)) = save {
            store.save(key, size);
        }
    }

    /// Reserve the version before queueing. A cover-only result or a failed
    /// Gallery probe must leave the column's slot available for a later read.
    pub(crate) fn gallery_reader(
        &self,
        item: &FileEntry,
    ) -> impl FnOnce() -> Option<[u32; 2]> + Send + 'static {
        let result = Self::entry(&mut self.entries().lock(), item).result.clone();
        let path = item.path.clone();
        let version = item.into();
        let cache = self.clone();
        move || {
            let mut measured = None;
            let reading = result.get_or_try_init(|| {
                let frame = dimensions::read_for_gallery(&path).ok_or(None)?;
                let size = frame.encoded.ok_or(frame.display)?;
                measured = Some(frame);
                Ok(Reading::known(size))
            });
            let cached = match reading {
                Err(display) => return display,
                Ok(read) => read,
            };
            // A column or disk hit gives no information about rotation,
            // pixel aspect or a possible embedded cover.
            let frame = measured.or_else(|| dimensions::read_for_gallery(&path))?;
            if measured.is_some() || cached.size.is_none() {
                if let Some(size) = frame.encoded {
                    cache.publish(&path, version, &result, size);
                }
            }
            frame.display
        }
    }

    /// Only workers may wait for another reader. No cache lock is held during I/O.
    fn resolve(
        &self,
        path: &Path,
        version: FileVersion,
        result: &Arc<OnceCell<Reading>>,
    ) -> Reading {
        let mut loaded = false;
        let reading = *result.get_or_init(|| {
            let read = dimensions::read(path);
            let retry_at = matches!(read, Err(PropertyReadError::Deferred))
                .then(|| Instant::now() + RETRY_DELAY);
            loaded = true;
            Reading {
                size: read.ok().flatten(),
                retry_at,
            }
        });
        if let (true, Some(size)) = (loaded, reading.size) {
            self.publish(path, version, result, size);
        }
        reading
    }

    fn eligible(item: &FileEntry) -> bool {
        !item.is_dir
            && item.sync_status != SyncStatus::CloudOnly
            && dimensions::may_have_dimensions(&item.path)
    }

    pub(super) fn shutdown(&self) {
        if let Some(store) = &self.0.disk {
            store.shutdown();
        }
    }

    /// Both panes may be interested in one job. Only the first schedules it;
    /// leaving both viewports drops the last strong reference to a queued job.
    fn request(
        &self,
        item: &FileEntry,
        ctx: &egui::Context,
        jobs: &mut Vec<Weak<Load>>,
    ) -> Option<Arc<Load>> {
        if !Self::eligible(item) {
            return None;
        }
        let mut entries = self.entries().lock();
        let entry = Self::entry(&mut entries, item);
        if let Some(reading) = entry.result.get() {
            if let Some(at) = reading.retry_at {
                ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
            }
            return None;
        }
        if let Some(load) = entry.queued.upgrade() {
            return Some(load);
        }
        let load = Arc::new(Load {
            path: item.path.clone(),
            version: entry.version,
            result: entry.result.clone(),
        });
        entry.queued = Arc::downgrade(&load);
        jobs.push(entry.queued.clone());
        Some(load)
    }

    pub(crate) fn peek(&self, item: &FileEntry) -> Option<[u32; 2]> {
        if item.is_dir || item.sync_status == SyncStatus::CloudOnly {
            return None;
        }
        let entries = self.0.entries.get()?.lock();
        let entry = entries.peek(item.path.as_path())?;
        if entry.version != FileVersion::from(item) {
            return None;
        }
        entry.result.get()?.size
    }

    pub(super) fn invalidate(&self, path: &Path) -> bool {
        let mut entries = self.0.entries.get().map(|entries| entries.lock());
        let removed = entries
            .as_mut()
            .is_some_and(|entries| entries.pop(path).is_some());
        if let Some(store) = &self.0.disk {
            if dimensions::may_have_dimensions(path) {
                store.forget(path);
            }
        }
        removed
    }

    pub(super) fn take_changes(&self) -> bool {
        self.0.changed.swap(false, Ordering::AcqRel)
    }
}

impl super::ColumnState {
    pub(crate) fn shutdown_dimensions(&self) {
        self.media.shutdown();
    }
}
