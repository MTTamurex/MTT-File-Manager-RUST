//! The UI retains only the current pane's visible and nearby file requests.
//! Queues hold weak references, so a jump can skip obsolete I/O immediately.
use super::*;
use std::panic::{catch_unwind, AssertUnwindSafe};

const MAX_PENDING: usize = 64;

#[derive(Default)]
pub(in crate::app::column_state) struct Viewport {
    pending: Vec<Arc<Load>>,
}

impl Viewport {
    fn update<'a>(
        &mut self,
        cache: &Cache,
        ctx: &egui::Context,
        items: impl Iterator<Item = &'a FileEntry>,
    ) -> Vec<Weak<Load>> {
        let mut jobs = Vec::new();
        // Keep the previous references alive until overlapping rows have
        // renewed their interest. Only misses count towards the queue limit.
        self.pending = items
            .filter_map(|item| cache.request(item, ctx, &mut jobs))
            .take(MAX_PENDING)
            .collect();
        jobs
    }
}

impl Cache {
    #[cfg(test)]
    pub(super) fn run_queued(&self, load: Arc<Load>) {
        let job = Arc::downgrade(&load);
        self.restore_batch(std::slice::from_ref(&job));
        self.read_visible(job, &egui::Context::default());
    }

    /// Read all available keys in one SQLite transaction before opening any
    /// originals. Never keep a queued file alive while waiting for the store.
    fn restore_batch(&self, jobs: &[Weak<Load>]) {
        let Some(store) = &self.0.disk else { return };
        let mut keys = Vec::new();
        let mut slots = Vec::new();
        for job in jobs {
            let Some(load) = job.upgrade() else { continue };
            if load.result.get().is_some() {
                continue;
            }
            if let Some(key) = Key::new(&load.path, load.version) {
                keys.push(key);
                slots.push(job);
            }
        }
        if keys.is_empty() {
            return;
        }
        for (slot, size) in slots.into_iter().zip(store.lookup(keys)) {
            if let (Some(load), Some(size)) = (slot.upgrade(), size) {
                self.restore(&load.result, size);
            }
        }
    }

    fn read_visible(&self, job: Weak<Load>, ctx: &egui::Context) {
        let Some(load) = job.upgrade() else { return };
        // A detached Rayon task must never unwind into the pool.
        if catch_unwind(AssertUnwindSafe(|| {
            self.resolve(&load.path, load.version, &load.result)
        }))
        .is_err()
        {
            let _ = load.result.set(Reading {
                size: None,
                retry_at: Some(Instant::now() + RETRY_DELAY),
            });
        }
        ctx.request_repaint();
    }
}

impl crate::app::column_state::ColumnState {
    pub(crate) fn request_dimensions<'a>(
        &mut self,
        ctx: &egui::Context,
        items: impl Iterator<Item = &'a FileEntry>,
    ) {
        let Some(viewport) = self.display_sources.dimensions() else {
            return;
        };
        let mut jobs = viewport.update(&self.media, ctx, items);
        if jobs.is_empty() {
            return;
        }
        let cache = self.media.clone();
        let ctx = ctx.clone();
        let Some(pool) = dimensions::readers() else {
            rayon::spawn_fifo(move || {
                cache.restore_batch(&jobs);
                ctx.request_repaint();
                for job in jobs {
                    cache.read_visible(job, &ctx);
                }
            });
            return;
        };
        pool.spawn_fifo(move || {
            cache.restore_batch(&jobs);
            // A parallel scan or Gallery probe may also have finished while
            // SQLite was running. Only send unresolved, still wanted files.
            let mut ready = false;
            jobs.retain(|job| {
                let Some(load) = job.upgrade() else {
                    return false;
                };
                let resolved = load.result.get().is_some();
                ready |= resolved;
                !resolved
            });
            if ready {
                ctx.request_repaint();
            }
            for job in jobs {
                let cache = cache.clone();
                let ctx = ctx.clone();
                pool.spawn_fifo(move || cache.read_visible(job, &ctx));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_panes_keep_one_job_until_both_leave_the_row() {
        let ctx = egui::Context::default();
        let cache = Cache::default();
        let files = ["first.jpg", "shared.mp4", "next.png", "last.mpg"]
            .map(|path| FileEntry::from_path(path.into(), false));
        let mut left = Viewport::default();
        let mut right = Viewport::default();
        let jobs = left.update(&cache, &ctx, files[..3].iter());
        assert_eq!(jobs.len(), 3);
        assert!(right.update(&cache, &ctx, files[1..2].iter()).is_empty());
        let next = left.update(&cache, &ctx, files[2..].iter());
        assert_eq!(next.len(), 1);
        assert!(jobs[0].upgrade().is_none());
        assert!(jobs[1].upgrade().is_some());
        assert!(jobs[2].upgrade().is_some());
        assert_eq!(next[0].upgrade().unwrap().path, files[3].path);
        right.update(&cache, &ctx, std::iter::empty());
        assert!(jobs[1].upgrade().is_none());
        assert!(jobs[2].upgrade().is_some());
        drop(left);
        assert!(jobs[2].upgrade().is_none());
        assert!(next[0].upgrade().is_none());
        assert_eq!(right.update(&cache, &ctx, files.iter()).len(), 4);
    }

    #[test]
    fn navigation_and_hidden_columns_release_only_their_own_requests() {
        use crate::app::column_state::display_source::DisplaySources;
        let ctx = egui::Context::default();
        let cache = Cache::default();
        let files = ["first.png", "second.png"].map(|p| FileEntry::from_path(p.into(), false));
        let mut sources = DisplaySources::default();
        let mut show = |pane| {
            sources.set(pane, Some((1, Path::new("folder"))));
            sources
                .dimensions()
                .unwrap()
                .update(&cache, &ctx, std::iter::once(&files[pane]))
        };
        let left = show(0);
        let right = show(1);
        assert!(show(0).is_empty());
        sources.set(0, Some((2, Path::new("other"))));
        assert!(left[0].upgrade().is_none());
        assert!(right[0].upgrade().is_some());
        sources.set(1, Some((1, Path::new("folder"))));
        sources
            .dimensions()
            .unwrap()
            .update(&cache, &ctx, std::iter::empty());
        assert!(right[0].upgrade().is_none());
    }

    #[test]
    fn disk_batch_keeps_hits_aligned_across_cancelled_and_unversioned_rows() {
        let ctx = egui::Context::default();
        let disk = ThumbnailDiskCache::new_in_memory().unwrap();
        let cache = Cache::with_disk(Arc::new(disk));
        let mut files = ["first.jpg", "skip.jpg", "unknown.png", "last.mp4"]
            .map(|p| FileEntry::from_path(p.into(), false));
        for (i, item) in files.iter_mut().enumerate() {
            if i != 2 {
                item.size = 100;
                item.modified = 1;
                cache.0.disk.as_ref().unwrap().save(
                    Key::new(&item.path, (&*item).into()).unwrap(),
                    [100 + i as u32, 90],
                );
            }
        }
        let mut viewport = Viewport::default();
        let jobs = viewport.update(&cache, &ctx, files.iter());
        viewport.update(&cache, &ctx, [0, 2, 3].map(|i| &files[i]).into_iter());
        cache.restore_batch(&jobs);
        assert_eq!(cache.peek(&files[0]), Some([100, 90]));
        assert_eq!(cache.peek(&files[1]), None);
        assert_eq!(cache.peek(&files[2]), None);
        assert_eq!(cache.peek(&files[3]), Some([103, 90]));
    }

    #[test]
    fn a_jump_discards_queued_reads_and_retains_visible_files_in_order() {
        let ctx = egui::Context::default();
        let cache = Cache::default();
        let mut viewport = Viewport::default();
        let files: Vec<_> = (0..128)
            .map(|i| FileEntry::from_path(format!("file{i}.png").into(), false))
            .collect();
        let queued = viewport.update(&cache, &ctx, files.iter());
        assert_eq!(queued.len(), MAX_PENDING);
        let wanted = [99, 100, 101, 98, 97];
        let current = viewport.update(&cache, &ctx, wanted.iter().map(|&i| &files[i]));
        for job in queued {
            assert!(job.upgrade().is_none());
            cache.read_visible(job, &ctx);
        }
        let entries = cache.entries().lock();
        assert!(entries.peek(&files[0].path).unwrap().result.get().is_none());
        assert_eq!(current.len(), wanted.len());
        for (job, index) in current.iter().zip(wanted) {
            assert_eq!(job.upgrade().unwrap().path, files[index].path);
        }
    }
}
