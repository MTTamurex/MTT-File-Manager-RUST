//! Fetch the shape of nearby media before the workers decode their pixels.
//! Each panel owns at most one batch. Replacing a listing drops its results.
use super::FileEntry;
use crate::domain::file_entry::FileVersion;
use crate::infrastructure::disk_cache::ThumbnailDiskCache;
use eframe::egui;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

const BATCH_SIZE: usize = 96;

#[derive(Clone, Copy)]
enum State {
    Unseen,
    Ready(f32),
    Done,
}

#[derive(Default)]
struct Batch {
    files: Vec<(PathBuf, FileVersion)>,
    indices: Vec<(usize, u64)>,
    result: OnceLock<Vec<Option<[u32; 2]>>>,
}

#[derive(Clone, Default)]
pub(super) struct Hints {
    states: Vec<State>,
    pending: Option<Arc<Batch>>,
}

impl Hints {
    pub(super) fn new(count: usize) -> Self {
        Self {
            states: vec![State::Unseen; count],
            pending: None,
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
        let Some(batch) = &self.pending else { return };
        let Some(sizes) = batch.result.get() else {
            return;
        };
        for ((&(index, epoch), (path, version)), size) in
            batch.indices.iter().zip(&batch.files).zip(sizes)
        {
            let state = &mut self.states[index];
            if !matches!(state, State::Unseen) {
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
                Some([w, h]) => State::Ready(*w as f32 / *h as f32),
                None => State::Done,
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
        for index in indices {
            if !matches!(self.states[index], State::Unseen) {
                continue;
            }
            let item = &items[index];
            if item.is_dir
                || item.modified == 0
                || !crate::ui::preview_panel::ts_preview::known_media(ctx, item)
            {
                self.states[index] = State::Done;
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
        hints.pending.as_ref().unwrap().result.wait();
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
