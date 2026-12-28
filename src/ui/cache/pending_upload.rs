use super::{CacheManager, FxHashSet, MAX_PENDING_UPLOAD_SET_ITEMS, THUMBNAIL_REQUEST_COOLDOWN};
use crate::domain::thumbnail::ThumbnailData;
use crate::workers::thumbnail::processing::get_bucket_size;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(crate) fn thumbnail_needs_load(
    texture: Option<&eframe::egui::TextureHandle>,
    history: &lru::LruCache<PathBuf, u32>,
    path: &Path,
    desired_bucket: u32,
) -> bool {
    let Some(texture) = texture else { return true };
    if let Some(&attempted) = history.peek(path) {
        return attempted < desired_bucket;
    }
    // A retained texture can outlive its request history. Check its dimensions
    // only until the next dispatch records the attempt, even for a tiny source.
    let [width, height] = texture.size();
    width.max(height) < desired_bucket as usize
}

impl CacheManager {
    pub(crate) fn has_thumbnail_state(&self, path: &PathBuf) -> bool {
        self.has_thumbnail(path)
            || self.has_rgba_data(path)
            || self.is_failed(path)
            || self.is_loading(path)
            || self.is_pending_upload(path)
            || self.attempted_thumbnail_bucket.contains(path)
    }

    /// Only a larger request may bypass the cooldown. A cancelled upgrade
    /// lowers the displayed quality history while its last dispatch stays put.
    pub(crate) fn thumbnail_bucket_throttled(&self, path: &Path, bucket: u32) -> bool {
        self.thumbnail_retry_after(path, bucket).is_some()
    }

    pub(crate) fn thumbnail_retry_after(&self, path: &Path, bucket: u32) -> Option<Duration> {
        self.thumbnail_request_debounce
            .peek(path)
            .filter(|(_, previous)| bucket <= *previous)
            .and_then(|(sent, _)| THUMBNAIL_REQUEST_COOLDOWN.checked_sub(sent.elapsed()))
            .filter(|remaining| !remaining.is_zero())
    }

    pub(crate) fn commit_thumbnail_request(&mut self, path: &PathBuf, bucket: u32) {
        // After eviction a new low-resolution load replaces the old quality
        // history. Until then the cooldown and any queued upgrade still apply.
        if bucket < crate::domain::thumbnail::MAX_THUMBNAIL_SIDE
            && !self.has_thumbnail(path)
            && !self.is_pending_upload(path)
        {
            self.attempted_thumbnail_bucket.put(path.clone(), bucket);
        } else {
            self.note_attempted_thumbnail_bucket(path, bucket);
        }
        self.record_thumbnail_dispatch(path, bucket);
    }

    pub(crate) fn retain_thumbnail_requests(
        &mut self,
        pending: &mut VecDeque<ThumbnailData>,
        keep: &FxHashSet<PathBuf>,
        generation: usize,
    ) {
        for path in self.loading_set.remove_except(keep) {
            self.retry_cancelled_thumbnail_upgrade(&path);
        }
        pending.retain_mut(|thumbnail| {
            if keep.contains(&thumbnail.path) {
                thumbnail.generation = generation;
                return true;
            }
            self.discard_pending_upload(&thumbnail.path, thumbnail.width.max(thumbnail.height));
            false
        });
        self.pending_upload_set.retain(|path| keep.contains(path));
    }

    pub fn is_pending_upload(&self, path: &PathBuf) -> bool {
        self.pending_upload_set.contains(path)
    }

    pub fn start_pending_upload(&mut self, path: PathBuf) {
        if self.pending_upload_set.len() >= MAX_PENDING_UPLOAD_SET_ITEMS
            && !self.pending_upload_set.contains(&path)
        {
            log::warn!(
                "[CACHE] pending_upload_set reached {} entries; clearing stale markers",
                self.pending_upload_set.len()
            );
            self.pending_upload_set.clear();
        }
        self.pending_upload_set.insert(path);
    }

    pub fn finish_pending_upload(&mut self, path: &PathBuf) {
        self.pending_upload_set.remove(path);
    }

    pub(crate) fn finish_thumbnail_upload(&mut self, path: &PathBuf, bucket: u32) {
        self.finish_pending_upload(path);
        // A merged scan can have decoded a larger bucket than the UI asked
        // for. Conversely, a deferred retry can replace an evicted texture
        // with smaller pixels. Keep any *current* upgrade in the history.
        if let Some(previous) = self.attempted_thumbnail_bucket.peek_mut(path) {
            if bucket > *previous || !self.loading_set.contains(path) {
                *previous = bucket;
            }
        } else {
            self.attempted_thumbnail_bucket.put(path.clone(), bucket);
        }
    }

    /// A discarded upgrade proves the displayed texture isn't the best
    /// available. Allow that upgrade again without clearing the cooldown for
    /// ordinary requests or retrying intrinsically small images in a loop.
    pub(crate) fn discard_pending_upload(&mut self, path: &PathBuf, discarded_side: u32) {
        self.finish_pending_upload(path);
        self.reopen_thumbnail_upgrade(path, Some(discarded_side));
    }

    /// Ignore late completions with no active request, including scan-only work.
    pub(crate) fn cancel_thumbnail_load(&mut self, path: &PathBuf) {
        if self.loading_set.remove(path) {
            self.retry_cancelled_thumbnail_upgrade(path);
        }
    }

    /// A queued worker job was cancelled before it could report a pixel size.
    pub(crate) fn retry_cancelled_thumbnail_upgrade(&mut self, path: &PathBuf) {
        self.reopen_thumbnail_upgrade(path, None);
    }

    fn reopen_thumbnail_upgrade(&mut self, path: &PathBuf, discarded_side: Option<u32>) {
        let Some(texture) = self.texture_cache.peek(path) else {
            return;
        };
        if self.is_loading(path) || self.is_pending_upload(path) {
            return;
        }
        let [w, h] = texture.size();
        let cached_side = w.max(h) as u32;
        if discarded_side.is_none_or(|side| side > cached_side) {
            if let Some(attempted) = self.attempted_thumbnail_bucket.peek_mut(path) {
                *attempted = (*attempted).min(get_bucket_size(cached_side));
            }
        }
    }
}

#[test]
fn reactivating_previews_retries_a_small_texture_only_once() {
    use eframe::egui;

    let ctx = egui::Context::default();
    let mut cache = CacheManager::new();
    let path = PathBuf::from("image.png");
    let needs_load = |cache: &CacheManager| {
        thumbnail_needs_load(
            cache.texture_cache.peek(&path),
            &cache.attempted_thumbnail_bucket,
            &path,
            512,
        )
    };
    for side in [128, 512] {
        let image = egui::ColorImage::filled([1, side], egui::Color32::WHITE);
        cache.put_thumbnail(
            path.clone(),
            ctx.load_texture("test", image, Default::default()),
        );
        cache.commit_thumbnail_request(&path, 512);
        assert!(!needs_load(&cache));
        // Disabling thumbnails drops request history but keeps the texture.
        cache.forget_thumbnail_requests();
        assert_eq!(needs_load(&cache), side < 512);
        cache.commit_thumbnail_request(&path, 512);
        assert!(!needs_load(&cache));
    }
    cache.texture_cache.pop(&path);
    assert!(needs_load(&cache));
}

#[test]
fn a_soft_reload_tracks_thumbnail_work_before_the_first_texture_exists() {
    let mut cache = CacheManager::new();
    let path = PathBuf::from("image.png");
    assert!(!cache.has_thumbnail_state(&path));
    cache.start_loading(path.clone());
    assert!(cache.has_thumbnail_state(&path));
    cache.finish_loading(&path);
    cache.start_pending_upload(path.clone());
    assert!(cache.has_thumbnail_state(&path));
    cache.finish_pending_upload(&path);
    assert!(!cache.has_thumbnail_state(&path));
}

#[test]
fn dropped_upgrade_observes_its_own_cooldown_but_a_larger_request_can_run() {
    use eframe::egui;
    let ctx = egui::Context::default();
    let mut cache = CacheManager::new();
    let path = PathBuf::from("image.png");
    let image = egui::ColorImage::filled([128, 64], egui::Color32::WHITE);
    cache.commit_thumbnail_request(&path, 128);
    cache.put_thumbnail(
        path.clone(),
        ctx.load_texture("test", image, Default::default()),
    );
    assert!(!cache.thumbnail_bucket_throttled(&path, 256));
    cache.commit_thumbnail_request(&path, 256);
    cache.start_pending_upload(path.clone());
    cache.discard_pending_upload(&path, 256);
    assert_eq!(cache.attempted_thumbnail_bucket_for(&path), Some(128));
    assert!(cache.thumbnail_bucket_throttled(&path, 256));
    assert!(!cache.thumbnail_bucket_throttled(&path, 512));
    cache.commit_thumbnail_request(&path, 512);
    cache.start_loading(path.clone());
    cache.cancel_thumbnail_load(&path);
    assert!(cache.thumbnail_bucket_throttled(&path, 512));
    cache.thumbnail_request_debounce.peek_mut(&path).unwrap().0 -= Duration::from_millis(100);
    let remaining = cache.thumbnail_retry_after(&path, 512).unwrap();
    assert!(remaining <= THUMBNAIL_REQUEST_COOLDOWN - Duration::from_millis(100));
    assert_eq!(cache.thumbnail_retry_after(&path, 1024), None);
    cache.thumbnail_request_debounce.peek_mut(&path).unwrap().0 -= THUMBNAIL_REQUEST_COOLDOWN;
    assert!(!cache.thumbnail_bucket_throttled(&path, 512));
}

#[test]
fn a_cold_reload_after_eviction_can_upgrade_again_at_rest() {
    use eframe::egui;

    let ctx = egui::Context::default();
    let mut cache = CacheManager::new();
    let path = PathBuf::from("image.png");
    let texture = |side| {
        let image = egui::ColorImage::filled([side, 1], egui::Color32::WHITE);
        ctx.load_texture("test", image, Default::default())
    };
    cache.commit_thumbnail_request(&path, 512);
    cache.put_thumbnail(path.clone(), texture(512));
    cache.commit_thumbnail_request(&path, 128);
    assert_eq!(cache.attempted_thumbnail_bucket_for(&path), Some(512));
    // An earlier, larger extraction stays in the quality history, but only
    // the most recent dispatch determines the size of a throttled retry.
    assert!(cache.thumbnail_bucket_throttled(&path, 128));
    assert!(!cache.thumbnail_bucket_throttled(&path, 256));

    cache.trim_thumbnail_caches(0, 0, 0, None);
    assert!(cache.should_throttle_thumbnail_request(&path));
    cache.commit_thumbnail_request(&path, 128);
    cache.put_thumbnail(path.clone(), texture(128));
    assert_eq!(cache.attempted_thumbnail_bucket_for(&path), Some(128));
    cache.commit_thumbnail_request(&path, 512);
    cache.start_pending_upload(path.clone());
    cache.trim_thumbnail_caches(0, 0, 0, None);
    cache.commit_thumbnail_request(&path, 128);
    assert_eq!(cache.attempted_thumbnail_bucket_for(&path), Some(512));
}

#[test]
fn navigation_reopens_only_upgrades_dropped_from_the_shared_queue() {
    use eframe::egui;
    let ctx = egui::Context::default();
    let mut cache = CacheManager::new();
    let [queued, loading, visible] =
        ["queued.jpg", "loading.jpg", "visible.jpg"].map(PathBuf::from);
    let image = egui::ColorImage::filled([128, 64], egui::Color32::WHITE);
    let texture = ctx.load_texture("test", image, Default::default());
    let mut pending = VecDeque::new();
    for path in [&queued, &loading, &visible] {
        cache.put_thumbnail(path.clone(), texture.clone());
        cache.commit_thumbnail_request(path, 512);
        if path == &loading {
            cache.start_loading(path.clone());
            continue;
        }
        cache.start_pending_upload(path.clone());
        pending.push_back(ThumbnailData {
            path: path.clone(),
            image_data: vec![0; 512 * 4].into(),
            width: 512,
            height: 1,
            requested_bucket: 512,
            generation: 1,
            request_epoch: 0,
            priority: crate::workers::thumbnail::ThumbnailPriority::Interactive,
            not_found: false,
            premultiplied: true,
        });
    }
    cache.retain_thumbnail_requests(&mut pending, &FxHashSet::from_iter([visible.clone()]), 2);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].path, visible);
    assert_eq!(pending[0].generation, 2);
    assert!(cache.is_pending_upload(&visible));
    assert_eq!(cache.attempted_thumbnail_bucket_for(&visible), Some(512));
    for path in [&queued, &loading] {
        assert!(!cache.is_loading(path) && !cache.is_pending_upload(path));
        assert_eq!(cache.attempted_thumbnail_bucket_for(path), Some(128));
        assert!(cache.should_throttle_thumbnail_request(path));
    }
}

#[test]
fn cancellation_only_reopens_an_upgrade_after_all_other_work_finishes() {
    use eframe::egui;

    let ctx = egui::Context::default();
    let mut cache = CacheManager::new();
    let path = PathBuf::from("image.png");
    let image = egui::ColorImage::filled([128, 64], egui::Color32::WHITE);
    cache.put_thumbnail(
        path.clone(),
        ctx.load_texture("test", image, Default::default()),
    );
    cache.note_attempted_thumbnail_bucket(&path, 512);
    cache.note_thumbnail_request_sent(&path);
    cache.start_pending_upload(path.clone());
    cache.retry_cancelled_thumbnail_upgrade(&path);
    assert_eq!(cache.attempted_thumbnail_bucket_for(&path), Some(512));
    cache.start_loading(path.clone());
    cache.discard_pending_upload(&path, 512);
    assert_eq!(cache.attempted_thumbnail_bucket_for(&path), Some(512));
    cache.cancel_thumbnail_load(&path);
    assert_eq!(cache.attempted_thumbnail_bucket_for(&path), Some(128));
    assert!(cache.should_throttle_thumbnail_request(&path));
    cache.note_attempted_thumbnail_bucket(&path, 512);
    cache.cancel_thumbnail_load(&path);
    assert_eq!(cache.attempted_thumbnail_bucket_for(&path), Some(512));
}

#[test]
fn only_discarding_better_pixels_reopens_the_quality_upgrade() {
    use eframe::egui;

    let ctx = egui::Context::default();
    let mut cache = CacheManager::new();
    let path = PathBuf::from("image.png");
    let image = egui::ColorImage::filled([128, 256], egui::Color32::WHITE);
    cache.put_thumbnail(
        path.clone(),
        ctx.load_texture("test", image, Default::default()),
    );
    cache.note_thumbnail_request_sent(&path);
    cache.note_attempted_thumbnail_bucket(&path, 512);
    for (discarded_side, expected) in [(128, 512), (256, 512), (512, 256)] {
        cache.start_pending_upload(path.clone());
        cache.discard_pending_upload(&path, discarded_side);
        assert!(!cache.is_pending_upload(&path));
        assert_eq!(cache.attempted_thumbnail_bucket_for(&path), Some(expected));
        assert!(cache.should_throttle_thumbnail_request(&path));
    }
}
