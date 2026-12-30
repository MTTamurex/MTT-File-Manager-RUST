//! One original dimension pair per file version, shared by both panes and all column workers.
use super::RETRY_DELAY;
use crate::domain::file_entry::{FileEntry, FileVersion, SyncStatus};
use crate::infrastructure::disk_cache::{
    media_dimensions::{Key, Store},
    ThumbnailDiskCache,
};
use crate::infrastructure::windows::{column_properties::PropertyReadError, metadata::dimensions};
use eframe::egui;
use lru::LruCache;
use parking_lot::Mutex;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, OnceLock,
};
use std::time::{Duration, Instant};

mod listing;
pub(super) use listing::{Cell, Listing};
#[cfg(test)]
mod tests;

#[derive(Clone, Default)]
pub(super) struct Cache(Arc<Shared>);

#[derive(Default)]
struct Shared {
    entries: OnceLock<Mutex<LruCache<PathBuf, Entry>>>,
    changed: AtomicBool,
    disk: Option<Store>,
}

struct Entry {
    version: FileVersion,
    confirmed_local: bool,
    result: Arc<OnceLock<Reading>>,
}

#[derive(Clone, Copy)]
struct Reading {
    size: Option<[u32; 2]>,
    retry_at: Option<Instant>,
}

impl Entry {
    fn new(version: FileVersion, confirmed_local: bool) -> Self {
        Self {
            version,
            confirmed_local,
            result: Arc::default(),
        }
    }
}

pub(super) struct Load {
    path: PathBuf,
    version: FileVersion,
    result: Arc<OnceLock<Reading>>,
    cache: Cache,
}

impl Load {
    pub(super) fn run(self) {
        if let Some(store) = &self.cache.0.disk {
            if let Some(key) = Key::new(&self.path, self.version) {
                if let Some(size) = store.lookup(vec![key]).into_iter().next().flatten() {
                    self.cache.restore(&self.result, size);
                }
            }
        }
        self.cache.resolve(&self.path, self.version, &self.result);
    }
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

    fn restore(&self, result: &OnceLock<Reading>, size: [u32; 2]) {
        if result
            .set(Reading {
                size: Some(size),
                retry_at: None,
            })
            .is_ok()
        {
            self.0.changed.store(true, Ordering::Release);
        }
    }

    /// Only workers may wait for another reader. No cache lock is held during I/O.
    fn resolve(
        &self,
        path: &Path,
        version: FileVersion,
        result: &Arc<OnceLock<Reading>>,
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
            self.0.changed.store(true, Ordering::Release);
            if let Some(store) = &self.0.disk {
                if let Some(key) = Key::new(path, version) {
                    // Serialize enqueueing with invalidate(). An old worker must
                    // never repopulate a replaced file, even in the same second.
                    let entries = self.entries().lock();
                    if entries
                        .peek(path)
                        .is_some_and(|e| Arc::ptr_eq(result, &e.result))
                    {
                        store.save(key, size);
                    }
                }
            }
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

    /// A queued or running read owns a second reference. A rejected or cancelled
    /// job drops it, allowing the next visible frame to request the cell again.
    pub(super) fn request(&self, item: &FileEntry, ctx: &egui::Context) -> Option<Load> {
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
        if Arc::get_mut(&mut entry.result).is_none() {
            ctx.request_repaint_after(Duration::from_millis(100));
            return None;
        }
        Some(Load {
            path: item.path.clone(),
            version: entry.version,
            result: entry.result.clone(),
            cache: self.clone(),
        })
    }

    pub(super) fn peek(&self, item: &FileEntry) -> Option<[u32; 2]> {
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
