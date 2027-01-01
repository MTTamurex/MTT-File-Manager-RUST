//! Fetch the shape of nearby media before the workers decode their pixels.
//! Disk lookups and source reads run independently. A new projection drops
//! the old indices, but can reuse verified dimensions by file version.
use super::FileEntry;
use crate::domain::file_entry::FileVersion;
use crate::infrastructure::disk_cache::ThumbnailDiskCache;
use eframe::egui;
use lru::LruCache;
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

mod originals;

const BATCH_SIZE: usize = 96;

#[derive(Clone, Copy)]
enum State {
    Unseen,
    Ready(f32),
    // Visible and adjacent cache misses can be measured from a source header.
    Missing,
    AwaitingThumbnail,
    Done,
}

#[derive(Default)]
struct Batch {
    files: Vec<(PathBuf, FileVersion)>,
    indices: Vec<(usize, u64)>,
    result: OnceLock<Vec<Option<[u32; 2]>>>,
}

#[derive(Clone)]
pub(super) struct Hints {
    states: Vec<State>,
    pending: Option<Arc<Batch>>,
    originals: HashMap<usize, originals::Read>,
    recent: LruCache<PathBuf, (FileVersion, u64, f32)>,
}

impl Default for Hints {
    fn default() -> Self {
        Self::new(0)
    }
}

impl Hints {
    pub(super) fn new(count: usize) -> Self {
        Self {
            states: vec![State::Unseen; count],
            pending: None,
            originals: HashMap::new(),
            recent: LruCache::new(NonZeroUsize::new(BATCH_SIZE * 4).unwrap()),
        }
    }

    pub(super) fn reproject(&mut self, count: usize, same_folder: bool) {
        self.pending = None;
        self.originals.clear();
        self.states = vec![State::Unseen; count];
        if !same_folder || count == 0 {
            self.recent.clear();
        }
    }

    pub(super) fn restore(
        &mut self,
        items: &[FileEntry],
        epochs: &HashMap<PathBuf, u64>,
        indices: impl Iterator<Item = usize>,
    ) {
        if self.recent.is_empty() {
            return;
        }
        for index in indices {
            let item = &items[index];
            if !matches!(self.states[index], State::Unseen) {
                continue;
            }
            if let Some(&(version, epoch, ratio)) = self.recent.peek(&item.path) {
                if FileVersion::from(item) == version
                    && epochs.get(&item.path).copied().unwrap_or_default() == epoch
                {
                    self.states[index] = State::Ready(ratio);
                }
            }
        }
    }

    pub(super) fn needs_ratio(&self, index: usize) -> bool {
        self.states
            .get(index)
            .is_some_and(|state| !matches!(state, State::Done))
    }

    pub(super) fn defer(&mut self, index: usize, ratio: f32) {
        self.states[index] = State::Ready(ratio);
    }

    /// Start decoding only for active probes and files without a readable
    /// header. The estimated screen may contain many more files than will fit.
    pub(super) fn needs_early_thumbnail(&self, index: usize) -> bool {
        matches!(self.states[index], State::AwaitingThumbnail)
            || self.originals.contains_key(&index)
    }

    pub(super) fn measured(&self) -> Vec<bool> {
        self.states
            .iter()
            .map(|s| matches!(s, State::Done))
            .collect()
    }

    pub(super) fn restore_measured(&mut self, measured: Vec<bool>) {
        for (state, known) in self.states.iter_mut().zip(measured) {
            if known {
                *state = State::Done;
            }
        }
    }

    #[cfg(test)]
    pub(super) fn wait_for_batch(&self) {
        assert!(self.pending.is_some() || !self.originals.is_empty());
        if let Some(batch) = &self.pending {
            batch.result.wait();
        }
        for read in self.originals.values() {
            read.result.wait();
        }
    }

    /// A measured shape always wins, even if its pixels leave memory while
    /// the disk lookup is still running.
    pub(super) fn resolve(&mut self, index: usize, measured: Option<f32>) -> Option<f32> {
        let Some(state) = self.states.get_mut(index) else {
            return measured;
        };
        if measured.is_some() {
            *state = State::Done;
            return measured;
        }
        if let State::Ready(ratio) = *state {
            *state = State::Done;
            return Some(ratio);
        }
        None
    }

    pub(super) fn receive(&mut self, items: &[FileEntry], epochs: &HashMap<PathBuf, u64>) {
        self.receive_originals(items, epochs);
        let Some(batch) = &self.pending else { return };
        let Some(sizes) = batch.result.get() else {
            return;
        };
        for ((&(index, epoch), (path, version)), size) in
            batch.indices.iter().zip(&batch.files).zip(sizes)
        {
            let state = &mut self.states[index];
            if !matches!(*state, State::Unseen) {
                continue;
            }
            let item = &items[index];
            if item.path != *path
                || FileVersion::from(item) != *version
                || epochs.get(path).copied().unwrap_or_default() != epoch
            {
                continue;
            }
            *state = match size {
                Some([w, h]) => {
                    let ratio = *w as f32 / *h as f32;
                    self.recent.put(path.clone(), (*version, epoch, ratio));
                    State::Ready(ratio)
                }
                None => State::Missing,
            };
        }
        self.pending = None;
    }

    pub(super) fn request(
        &mut self,
        ctx: &egui::Context,
        items: &[FileEntry],
        epochs: &HashMap<PathBuf, u64>,
        cache: &Arc<ThumbnailDiskCache>,
        indices: impl Iterator<Item = usize>,
    ) {
        if self.pending.is_some() {
            return;
        }
        let mut batch = Batch::default();
        let mut skipped_disk = false;
        for index in indices {
            if !matches!(self.states[index], State::Unseen) {
                continue;
            }
            let item = &items[index];
            if item.is_dir || !crate::ui::preview_panel::ts_preview::known_media(ctx, item) {
                // Only the visible rows may request a TS signature. Leave
                // unknown streams eligible for the next cache lookup.
                if item.is_dir
                    || item.modified == 0
                    || !crate::infrastructure::windows::mpeg_ts::has_ts_extension(&item.path)
                {
                    self.states[index] = State::Done;
                }
                continue;
            }
            if item.modified == 0 {
                self.states[index] = State::Missing;
                skipped_disk = true;
                continue;
            }
            let epoch = epochs.get(&item.path).copied().unwrap_or_default();
            batch.indices.push((index, epoch));
            batch.files.push((item.path.clone(), item.into()));
            if batch.indices.len() == BATCH_SIZE {
                break;
            }
        }
        if batch.files.is_empty() {
            if skipped_disk {
                ctx.request_repaint();
            }
            return;
        }
        let batch = Arc::new(batch);
        let pending = Arc::downgrade(&batch);
        self.pending = Some(batch);
        let cache = Arc::clone(cache);
        let ctx = ctx.clone();
        rayon::spawn(move || {
            let Some(batch) = pending.upgrade() else {
                return;
            };
            // A detached Rayon task must not unwind out of its entry point.
            let result = catch_unwind(AssertUnwindSafe(|| {
                cache.thumbnail_dimensions(&batch.files)
            }))
            .unwrap_or_else(|_| vec![None; batch.files.len()]);
            let _ = batch.result.set(result);
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn item(name: &str) -> FileEntry {
        let mut item = FileEntry::from_path(name.into(), false);
        item.modified = 42;
        item
    }

    #[test]
    fn saved_dimensions_arrive_before_pixels_and_misses_are_not_retried() {
        let ctx = egui::Context::default();
        let cache = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
        let items = [item("image.jpg"), item("clip.mp4"), item("notes.txt")];
        cache
            .put(
                &items[0].path,
                UNIX_EPOCH + Duration::from_secs(42),
                128,
                &[255; 48],
                3,
                4,
            )
            .unwrap();
        let mut hints = Hints::new(items.len());
        let epochs = HashMap::new();
        hints.request(&ctx, &items, &epochs, &cache, [2, 1, 0].into_iter());
        let batch = hints.pending.as_ref().unwrap();
        assert_eq!(batch.indices, [(1, 0), (0, 0)]);
        batch.result.wait();
        hints.receive(&items, &epochs);
        assert_eq!(hints.resolve(0, None), Some(0.75));
        assert_eq!(hints.resolve(1, None), None);
        hints.request(&ctx, &items, &epochs, &cache, 0..items.len());
        assert!(hints.pending.is_none());
    }

    #[test]
    fn a_new_projection_reuses_only_matching_paths_versions_and_epochs() {
        let ctx = egui::Context::default();
        let disk = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
        let mut items = [item("one.jpg"), item("two.mp4"), item("three.png")];
        for entry in &items {
            disk.put(
                &entry.path,
                UNIX_EPOCH + Duration::from_secs(42),
                128,
                &[255; 32],
                4,
                2,
            )
            .unwrap();
        }
        let mut hints = Hints::new(items.len());
        let mut epochs = HashMap::new();
        hints.request(&ctx, &items, &epochs, &disk, 0..3);
        hints.wait_for_batch();
        hints.receive(&items, &epochs);
        items.reverse();
        items[0].size += 1;
        epochs.insert(items[1].path.clone(), 1);
        hints.reproject(items.len(), true);
        hints.restore(&items, &epochs, 0..3);
        assert_eq!(hints.resolve(0, None), None);
        assert_eq!(hints.resolve(1, None), None);
        assert_eq!(hints.resolve(2, None), Some(2.0));
        hints.reproject(items.len(), false);
        hints.restore(&items, &epochs, 0..3);
        assert_eq!(hints.resolve(2, None), None);
    }

    #[test]
    fn a_late_lookup_cannot_replace_a_measurement_or_a_changed_file() {
        let ctx = egui::Context::default();
        let cache = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
        let mut items = [item("a.jpg"), item("b.jpg"), item("c.jpg")];
        for file in &items {
            cache
                .put(
                    &file.path,
                    UNIX_EPOCH + Duration::from_secs(42),
                    128,
                    &[255; 48],
                    4,
                    3,
                )
                .unwrap();
        }
        let mut epochs = HashMap::new();
        let mut hints = Hints::new(items.len());
        hints.request(&ctx, &items, &epochs, &cache, 0..items.len());
        hints.wait_for_batch();
        assert_eq!(hints.resolve(0, Some(0.5)), Some(0.5));
        items[1].size += 1;
        epochs.insert(items[2].path.clone(), 1);
        hints.receive(&items, &epochs);
        for index in 0..items.len() {
            assert_eq!(hints.resolve(index, None), None);
        }
    }

    #[test]
    fn one_bounded_batch_at_a_time_follows_visual_order() {
        let ctx = egui::Context::default();
        let cache = Arc::new(ThumbnailDiskCache::new_in_memory().unwrap());
        let items = vec![item("image.jpg"); BATCH_SIZE + 10];
        let epochs = HashMap::new();
        let mut hints = Hints::new(items.len());
        hints.request(&ctx, &items, &epochs, &cache, (0..items.len()).rev());
        let first = hints.pending.clone().unwrap();
        assert_eq!(first.files.len(), BATCH_SIZE);
        assert_eq!(first.indices[0].0, items.len() - 1);
        hints.request(&ctx, &items, &epochs, &cache, 0..items.len());
        assert!(Arc::ptr_eq(hints.pending.as_ref().unwrap(), &first));
        first.result.wait();
        hints.receive(&items, &epochs);
        hints.request(&ctx, &items, &epochs, &cache, 0..items.len());
        assert_eq!(hints.pending.as_ref().unwrap().files.len(), 10);
    }
}
