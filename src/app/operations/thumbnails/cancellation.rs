//! Retire queued work independently from work a worker already claimed.
use super::{ImageViewerApp, Path, PathBuf, ThumbnailData};
use crate::ui::cache::{CacheManager, FxHashSet};
use crate::workers::thumbnail::{types::ThumbnailRequestSource, PriorityThumbnailQueue};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};

fn cancel_queued<'a>(
    queue: &PriorityThumbnailQueue,
    cache: &mut CacheManager,
    paths: impl IntoIterator<Item = &'a PathBuf>,
    session: u64,
    completed: &AtomicUsize,
) {
    let mut skipped = 0;
    for request in queue.take_pending_paths(paths) {
        if request.source == ThumbnailRequestSource::Normal
            && cache.loading_set.accepts(&request.path, request.load_id)
        {
            cache.cancel_thumbnail_load(&request.path);
        }
        if request.track_bulk_progress && request.bulk_session == Some(session) {
            skipped += 1;
        }
    }
    // The walker already counted these paths. No worker will finish them.
    if skipped > 0 {
        completed.fetch_add(skipped, Ordering::Relaxed);
    }
}

fn advance_epoch(epochs: &mut HashMap<PathBuf, u64>, path: &Path) -> u64 {
    let epoch = epochs.entry(path.to_path_buf()).or_default();
    *epoch = epoch.wrapping_add(1).max(1);
    *epoch
}

fn invalidate_pixels(
    cache: &mut CacheManager,
    pending: &mut VecDeque<ThumbnailData>,
    epochs: &mut HashMap<PathBuf, u64>,
    paths: FxHashSet<&PathBuf>,
) {
    pending.retain(|thumbnail| !paths.contains(&thumbnail.path));
    for path in paths {
        advance_epoch(epochs, path);
        cache.finish_loading(path);
        cache.finish_pending_upload(path);
        cache.forget_attempted_thumbnail_bucket(path);
        cache.texture_cache.pop(path);
        cache.pop_rgba_data(path);
        cache.failed_thumbnails.pop(path);
        crate::workers::thumbnail::remove_from_unsafe_registry(path);
        crate::workers::thumbnail::clear_failure_cache(path);
    }
}

impl ImageViewerApp {
    pub(in crate::app) fn bump_thumbnail_request_epoch(&mut self, path: &Path) -> u64 {
        advance_epoch(&mut self.thumbnail_request_epochs, path)
    }

    /// A proposed deletion can be cancelled. Keep the pixels and let a worker
    /// that already owns a request release its own marker.
    pub(in crate::app) fn cancel_queued_thumbnails<'a>(
        &mut self,
        paths: impl IntoIterator<Item = &'a PathBuf>,
    ) {
        cancel_queued(
            &self.thumbnail_queue,
            &mut self.cache_manager,
            paths,
            self.bulk_thumbnail_session.load(Ordering::Relaxed),
            &self.bulk_thumbnail_completed,
        );
    }

    /// A changed source invalidates queued, claimed and decoded work together.
    /// A deferred retry can already be in transit without a loading marker.
    pub(crate) fn invalidate_thumbnail_paths<'a>(
        &mut self,
        paths: impl IntoIterator<Item = &'a PathBuf>,
    ) {
        let paths: FxHashSet<_> = paths.into_iter().collect();
        if paths.is_empty() {
            return;
        }
        self.cancel_queued_thumbnails(paths.iter().copied());
        invalidate_pixels(
            &mut self.cache_manager,
            &mut self.pending_thumbnails,
            &mut self.thumbnail_request_epochs,
            paths,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workers::thumbnail::ThumbnailPriority;
    use eframe::egui;

    #[test]
    fn cancelling_a_separate_retry_keeps_the_claimed_request_for_the_same_file() {
        let mut cache = CacheManager::new();
        let queue = PriorityThumbnailQueue::new();
        let path = PathBuf::from("shared.png");
        let id = cache.loading_set.dispatch(&path);
        queue.push_for_view(
            path.clone(),
            5,
            512,
            ThumbnailPriority::Interactive,
            None,
            42,
            0,
            id,
        );
        assert_eq!(queue.claim().unwrap().load_id, Some(id));
        // A deferred probe can finish after the UI has dispatched a fresh load.
        queue.push(path.clone(), 5, 128, ThumbnailPriority::Prefetch, 42);
        cancel_queued(&queue, &mut cache, [&path], 1, &AtomicUsize::new(0));
        assert_eq!(queue.pending_count(), 0);
        assert_eq!(cache.loading_set.id(&path), Some(id));
    }

    #[test]
    fn changed_sources_retire_claimed_deferred_and_ready_pixels_across_panels() {
        let mut cache = CacheManager::new();
        let [claimed, deferred, ready, other] =
            ["claimed.png", "deferred.png", "ready.png", "other.png"].map(PathBuf::from);
        let mut epochs = HashMap::from([(deferred.clone(), 3)]);
        let mut pending = VecDeque::new();
        cache.start_loading(claimed.clone());
        cache.commit_thumbnail_request(&deferred, 512);
        for (path, generation) in [(&ready, 1), (&other, 2)] {
            cache.start_pending_upload(path.clone());
            pending.push_back(ThumbnailData {
                path: path.clone(),
                image_data: vec![255; 4].into(),
                width: 1,
                height: 1,
                requested_bucket: 128,
                generation,
                request_epoch: 0,
                priority: ThumbnailPriority::Interactive,
                not_found: false,
                premultiplied: true,
            });
        }
        invalidate_pixels(
            &mut cache,
            &mut pending,
            &mut epochs,
            FxHashSet::from_iter([&claimed, &deferred, &ready]),
        );
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].path, other);
        assert!(cache.is_pending_upload(&other));
        assert!(!epochs.contains_key(&other));
        for (path, late_epoch) in [(&claimed, 0), (&deferred, 3), (&ready, 0)] {
            assert!(!cache.has_thumbnail_state(path));
            assert!(!cache.should_throttle_thumbnail_request(path));
            assert!(epochs[path] > late_epoch);
        }
    }

    #[test]
    fn cancelling_a_queued_delete_reopens_the_upgrade_but_keeps_claimed_work() {
        let ctx = egui::Context::default();
        let image = egui::ColorImage::filled([128, 64], egui::Color32::WHITE);
        let texture = ctx.load_texture("test", image, Default::default());
        let mut cache = CacheManager::new();
        let queue = PriorityThumbnailQueue::new();
        let [claimed, queued] = ["claimed.jpg", "queued.jpg"].map(PathBuf::from);
        for path in [&claimed, &queued] {
            cache.put_thumbnail(path.clone(), texture.clone());
            cache.commit_thumbnail_request(path, 512);
            let id = cache.loading_set.dispatch(path);
            queue.push_for_view(
                path.clone(),
                1,
                512,
                ThumbnailPriority::Interactive,
                None,
                0,
                0,
                id,
            );
        }
        assert_eq!(queue.pop().unwrap().0, claimed);
        let paths = [claimed.clone(), queued.clone()];
        cancel_queued(&queue, &mut cache, &paths, 7, &AtomicUsize::new(0));
        assert!(cache.is_loading(&claimed));
        assert_eq!(cache.attempted_thumbnail_bucket_for(&claimed), Some(512));
        assert!(!cache.is_loading(&queued));
        assert_eq!(cache.attempted_thumbnail_bucket_for(&queued), Some(128));
        assert!(cache.has_thumbnail(&queued));
    }

    #[test]
    fn removing_shared_jobs_finishes_only_the_current_scans_work_once() {
        let queue = PriorityThumbnailQueue::new();
        let mut cache = CacheManager::new();
        let completed = AtomicUsize::new(0);
        let [shared, scan, retired] = ["shared.jpg", "scan.jpg", "retired.jpg"].map(PathBuf::from);
        for (path, session) in [(&shared, 7), (&scan, 7), (&retired, 6)] {
            queue.push_bulk_scan(
                path.clone(),
                1,
                512,
                ThumbnailPriority::Prefetch,
                0,
                session,
            );
        }
        let id = cache.loading_set.dispatch(&shared);
        queue.push_for_view(
            shared.clone(),
            1,
            128,
            ThumbnailPriority::Interactive,
            None,
            0,
            0,
            id,
        );
        // An independent UI request for this file is already with a worker.
        cache.start_loading(scan.clone());
        let paths = [shared.clone(), scan, shared, retired];
        cancel_queued(&queue, &mut cache, &paths, 7, &completed);
        assert_eq!(queue.pending_count(), 0);
        assert_eq!(completed.load(Ordering::Relaxed), 2);
        assert!(!cache.is_loading(&paths[0]));
        assert!(cache.is_loading(&paths[1]));
    }
}
